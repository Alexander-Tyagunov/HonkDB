//! The way back: a draft from a version, and a version that goes away for ever.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use honk_core::{ErrorCode, InputError, Result, Value, Writer};
use serde_json::{Map, Value as Json, json};

use crate::definition::BlockType;
use crate::draft::{Batch, known, values_of};
use crate::operation::{EraseVersion, RestoreDocument};
use crate::place::{GAP, check_root, check_slot, delete_all};
use crate::store::{
    BLOCKS, DOCUMENTS, Draft, PUBLIC_FILES, PUBLISHED, Source, VERSIONS, damaged, json_of, missing,
};
use crate::values;
use crate::version::{Body, Version, body, live, published};

impl Batch {
    /// The history of the records goes away too, so nothing of the version stays in the database. The
    /// draft and its history are other records.
    pub(crate) fn erase_version(
        &mut self,
        writer: &mut Writer<'_>,
        old: &EraseVersion,
    ) -> Result<Json> {
        let version = Version::get(writer, old.version)?;
        if live(writer)? == Some(version.id) {
            let error = "visitors see this version";
            return Err(InputError::new(error).hint("publish or go back first").into());
        }
        let mut documents: HashSet<String> =
            version.documents.iter().map(|entry| entry.sha256.clone()).collect();
        // The other versions, and all that they use.
        let last = writer.all(VERSIONS)?;
        for id in last.into_iter().filter(|id| *id != version.id) {
            for entry in Version::get(writer, id)?.documents {
                documents.remove(&entry.sha256);
            }
        }
        let (mut types, mut files) = (HashSet::new(), HashSet::new());
        for sha256 in &documents {
            let body = body(writer, sha256)?;
            types.extend(body.types.into_values());
            files.extend(body.media.into_values().map(|picture| picture.sha256));
        }
        let mut erased = Vec::new();
        for sha256 in &documents {
            if let Some((id, _)) = published(writer, sha256)? {
                erased.push((PUBLISHED, id));
            }
        }
        for (collection, id) in &erased {
            writer.write_content(collection, |w| w.purge(collection, *id))?;
        }
        // A type or a file can be a part of a document that stays.
        if !(types.is_empty() && files.is_empty()) {
            for id in writer.all(PUBLISHED)? {
                let values = writer.record(PUBLISHED, id)?;
                let body = values.as_ref().and_then(|values| json_of(values.get(1)?));
                let Some(body) = body.and_then(|json| serde_json::from_value::<Body>(json).ok())
                else {
                    // A definition of a type is no body.
                    continue;
                };
                body.types.values().for_each(|sha256| {
                    types.remove(sha256);
                });
                body.media.values().for_each(|picture| {
                    files.remove(&picture.sha256);
                });
            }
        }
        for sha256 in &types {
            if let Some((id, _)) = published(writer, sha256)? {
                writer.write_content(PUBLISHED, |w| w.purge(PUBLISHED, id))?;
            }
        }
        for sha256 in &files {
            for id in writer.ids(PUBLIC_FILES, "sha256", &Value::Str(sha256.as_str().into()))? {
                writer.write_content(PUBLIC_FILES, |w| w.purge(PUBLIC_FILES, id))?;
            }
        }
        writer.write_content(VERSIONS, |w| w.purge(VERSIONS, version.id))?;
        Ok(json!({ "version": version.id, "documents": documents.len(), "types": types.len(),
            "media": files.len() }))
    }

    /// The blocks keep their ids, so a comparison and an address inside a page still work.
    pub(crate) fn restore_document(
        &mut self,
        writer: &mut Writer<'_>,
        change: &RestoreDocument,
    ) -> Result<Json> {
        for collection in [VERSIONS, PUBLISHED] {
            writer.check_read(collection)?;
        }
        let version = Version::get(writer, change.version)?;
        let entry = version.documents.into_iter().find(|entry| entry.id == change.document);
        let entry = entry.ok_or_else(|| {
            missing(format!("version {} has no document {}", change.version, change.document))
        })?;
        let draft = Draft::find(writer, change.document)?;
        let draft = draft.ok_or_else(|| damaged("a document is missing"))?;
        let old = match &draft.path {
            Some(_) => {
                self.check_draft(&draft, change.seen.unwrap_or(0))?;
                draft.blocks(writer)?
            }
            None => {
                if let Some(other) = Draft::at(writer, &entry.path)? {
                    let error = format!("document {} has the path '{}' now", other.id, entry.path);
                    let hint = "move that one first";
                    return Err(InputError::new(error)
                        .code(ErrorCode::NotUnique)
                        .hint(hint)
                        .into());
                }
                let path = [(0, Value::Str(entry.path.as_str().into()))];
                writer.write_content(DOCUMENTS, |w| w.update(DOCUMENTS, draft.id, &path))?;
                Vec::new()
            }
        };
        let revision = self.touch(writer, draft.id)?;
        if draft.path.is_none() {
            self.is_new(draft.id, revision);
        }
        let body = body(writer, &entry.sha256)?;
        let private: HashMap<u64, Map<String, Json>> =
            old.iter().map(|block| (block.id, block.settings.clone())).collect();
        // All old blocks go away first, and come back with the same id. So no step has a wrong tree.
        delete_all(writer, &old)?;
        let mut kinds: HashMap<u64, Arc<BlockType>> = HashMap::new();
        let mut counts: HashMap<(u64, String), usize> = HashMap::new();
        for block in &body.blocks {
            let context = |error: InputError| error.context(format_args!("block {}", block.id));
            let stored = self.types.named(writer, &block.kind)?;
            let settings = &stored.block.definition.settings;
            let mut values = known(settings, &block.settings);
            for setting in settings.iter().filter(|setting| setting.private) {
                // A version has no private values, so the ones of the draft stay.
                let kept = private.get(&block.id).and_then(|old| old.get(&setting.name));
                values.extend(kept.map(|value| (setting.name.clone(), value.clone())));
            }
            let values = values::check(settings, &values, &mut |_, _| Ok(())).map_err(context)?;
            let slot = block.slot.clone();
            let mut rank = 0;
            match (block.parent, &slot) {
                (Some(parent), Some(slot)) => {
                    let outer =
                        kinds.get(&parent).ok_or_else(|| damaged("a published document"))?;
                    let count = counts.entry((parent, slot.clone())).or_default();
                    *count += 1;
                    check_slot(outer, slot, &stored.block, *count).map_err(context)?;
                    rank = i64::try_from(*count).unwrap_or(i64::MAX).saturating_mul(GAP);
                }
                _ => check_root(&stored.block).map_err(context)?,
            }
            let [_, (_, settings), (_, text)] = values_of(settings, &values, revision)?;
            let record = [
                Value::Int(draft.id.cast_signed()),
                block.parent.map_or(Value::Null, |parent| Value::Int(parent.cast_signed())),
                slot.map_or(Value::Null, |slot| Value::Str(slot.into())),
                Value::Int(rank),
                Value::Int(stored.id.cast_signed()),
                Value::Int(revision.cast_signed()),
                settings,
                text,
            ];
            writer.write_content(BLOCKS, |w| w.insert(BLOCKS, Some(block.id), &record))?;
            kinds.insert(block.id, stored.block);
        }
        self.forget_count(draft.id);
        Ok(json!({ "document": draft.id, "revision": revision, "blocks": body.blocks.len() }))
    }
}
