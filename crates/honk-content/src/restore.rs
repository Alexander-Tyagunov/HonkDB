//! The way back: a draft from a version, and a version that goes away for ever.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use honk_core::{ErrorCode, InputError, Result, Value, Writer};
use serde_json::{Map, Value as Json, json};

use crate::cost::memory_of;
use crate::definition::{BlockType, Kind, Setting};
use crate::draft::{Batch, known, values_of};
use crate::operation::{EraseVersion, RestoreDocument};
use crate::place::{GAP, check_root, check_slot, delete_all};
use crate::public::in_place;
use crate::render::{Picture, PublicBlock};
use crate::store::{
    BLOCKS, Block, DOCUMENTS, Draft, FACTS, FILES, PUBLIC_FILES, PUBLISHED, Source, Types,
    VERSIONS, damaged, json_of, missing, text_of,
};
use crate::uses::{self, can_use_files, files_in};
use crate::values;
use crate::version::{Facts, Version, body, facts, id_of, live};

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
            let facts = facts(writer, sha256)?;
            types.extend(facts.types.into_values());
            files.extend(facts.media);
            purge(writer, PUBLISHED, sha256)?;
            purge(writer, FACTS, sha256)?;
        }
        // A type or a file can be a part of a document that stays.
        if !(types.is_empty() && files.is_empty()) {
            for id in writer.all(FACTS)? {
                let values = writer.record(FACTS, id)?;
                let facts = values.and_then(|values| json_of(values.get(1)?));
                let facts = facts.and_then(|json| serde_json::from_value::<Facts>(json).ok());
                let facts = facts.ok_or_else(|| damaged("the facts of a document"))?;
                facts.types.values().for_each(|sha256| {
                    types.remove(sha256);
                });
                facts.media.iter().for_each(|sha256| {
                    files.remove(sha256);
                });
            }
        }
        types.iter().try_for_each(|sha256| purge(writer, PUBLISHED, sha256))?;
        files.iter().try_for_each(|sha256| purge(writer, PUBLIC_FILES, sha256))?;
        writer.write_content(VERSIONS, |w| w.purge(VERSIONS, version.id))?;
        Ok(
            json!({ "version": version.id, "document_count": documents.len(), "type_count": types.len(),
            "media_count": files.len() }),
        )
    }

    /// The blocks keep their ids, so a comparison and an address inside a page still work.
    pub(crate) fn restore_document(
        &mut self,
        writer: &mut Writer<'_>,
        change: &RestoreDocument,
    ) -> Result<Json> {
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
        let mut files = Files::of(writer, body.media, &old)?;
        let mut deleted = BTreeSet::new();
        let private: HashMap<u64, Map<String, Json>> =
            old.iter().map(|block| (block.id, block.settings.clone())).collect();
        // All old blocks go away first, and come back with the same id. So no step has a wrong tree.
        delete_all(writer, &old)?;
        let size = old.iter().map(|block| memory_of(&block.settings)).sum();
        self.resize(writer, draft.id, (size, 0))?;
        let mut kinds: HashMap<u64, Arc<BlockType>> = HashMap::new();
        let mut counts: HashMap<(u64, String), usize> = HashMap::new();
        for block in &body.blocks {
            let context = |error: InputError| error.context(format_args!("block {}", block.id));
            let stored = self.types.named(writer, &block.kind)?;
            let settings = &stored.block.definition.settings;
            let mut values = known(settings, &block.settings);
            files
                .bring_back(writer, settings, &mut values)
                .map_err(|error| in_place(error, &format!("block {}", block.id)))?;
            if let Some(old) = private.get(&block.id) {
                keep_private(settings, old, &mut values);
            }
            let values = values::check(settings, &values, &mut |_, _| Ok(())).map_err(context)?;
            self.resize(writer, draft.id, (0, memory_of(&values)))?;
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
            let [_, (_, json), (_, text)] = values_of(settings, &values, revision)?;
            let record = [
                Value::Int(draft.id.cast_signed()),
                block.parent.map_or(Value::Null, |parent| Value::Int(parent.cast_signed())),
                slot.map_or(Value::Null, |slot| Value::Str(slot.into())),
                Value::Int(rank),
                Value::Int(stored.id.cast_signed()),
                Value::Int(revision.cast_signed()),
                json,
                text,
            ];
            writer.write_content(BLOCKS, |w| w.insert(BLOCKS, Some(block.id), &record))?;
            if can_use_files(settings) {
                uses::save(writer, block.id, &files_in(settings, &values), true)?;
            }
            let mut links = Vec::new();
            values::references(settings, &values, &mut |kind, id| {
                if kind == Kind::Document {
                    links.push(id);
                }
            });
            for id in links {
                if Draft::find(writer, id)?.is_none_or(|draft| draft.path.is_none()) {
                    deleted.insert(id);
                }
            }
            kinds.insert(block.id, stored.block);
        }
        self.touch(writer, draft.id)?;
        self.forget_count(draft.id);
        let mut answer =
            json!({ "document": draft.id, "revision": revision, "block_count": body.blocks.len() });
        if !files.changed.is_empty() {
            answer["media_ids"] = files.changed.into();
        }
        if !deleted.is_empty() {
            // A publish is not possible before they come back, or before the links are gone.
            answer["deleted_documents"] = deleted.into_iter().collect();
        }
        Ok(answer)
    }
}

/// A version has no private values, so the ones of the draft stay, also in a group. An item of a list has no
/// name that says which one it was before, so there they go away.
fn keep_private(settings: &[Setting], old: &Map<String, Json>, values: &mut Map<String, Json>) {
    for setting in settings {
        let Some(before) = old.get(&setting.name) else { continue };
        if setting.private {
            values.insert(setting.name.clone(), before.clone());
        } else if let (Kind::Group, Some(before), Some(now)) = (
            setting.kind,
            before.as_object(),
            values.get_mut(&setting.name).and_then(Json::as_object_mut),
        ) {
            keep_private(&setting.items, before, now);
        }
    }
}

/// The files of a published document on their way back into the draft.
///
/// Afterwards, each of them gives the same public file and the same text for `alt` as in the version. An
/// editor can have deleted a file, or put another one into its record, so an id alone does not say this.
struct Files {
    /// By the ids in the version.
    old: BTreeMap<u64, Picture>,
    /// The files that the draft used before, by the SHA-256 of their bytes and their `alt`.
    of_draft: HashMap<(String, String), u64>,
    /// The id in the version and now.
    now: HashMap<u64, u64>,
    /// The ids in the version and now, for each file whose record is new or another one.
    changed: Map<String, Json>,
}

impl Files {
    fn of(writer: &mut Writer<'_>, old: BTreeMap<u64, Picture>, blocks: &[Block]) -> Result<Self> {
        let mut of_draft = HashMap::new();
        if !old.is_empty() {
            writer.check_read(FILES)?;
            writer.check_read(PUBLIC_FILES)?;
            let mut ids = BTreeSet::new();
            for block in blocks {
                ids.extend(uses::files_of(writer, block.id)?);
            }
            // The first of two equal ones wins, so the answer is always the same.
            for id in ids {
                if let Some(key) = file_and_alt(writer, id)? {
                    of_draft.entry(key).or_insert(id);
                }
            }
        }
        Ok(Self { old, of_draft, now: HashMap::new(), changed: Map::new() })
    }

    /// Makes sure that each file in the values is there, and changes the ids of the ones that are now in
    /// another record. The values are the public ones.
    fn bring_back(
        &mut self,
        writer: &mut Writer<'_>,
        settings: &[Setting],
        values: &mut Map<String, Json>,
    ) -> Result<()> {
        for id in files_in(settings, values) {
            if self.now.contains_key(&id) {
                continue;
            }
            let now = match self.old.get(&id) {
                Some(old) => find_or_make(writer, id, old, &self.of_draft)?,
                // It was no file for the type of that time.
                None => uses::check_file(writer, id).map(|()| (id, false))?,
            };
            self.now.insert(id, now.0);
            if now.1 || now.0 != id {
                self.changed.insert(id.to_string(), now.0.into());
            }
        }
        values::change_references(settings, values, &mut |kind, value| {
            let now = value.as_u64().and_then(|id| self.now.get(&id));
            if let Some(now) = now.filter(|_| kind != Kind::Document) {
                *value = (*now).into();
            }
        });
        Ok(())
    }
}

/// The record for a public file, and whether it is a new one.
fn find_or_make(
    writer: &mut Writer<'_>,
    id: u64,
    old: &Picture,
    others: &HashMap<(String, String), u64>,
) -> Result<(u64, bool)> {
    if is_same(writer, id, old)? {
        return Ok((id, false));
    }
    let public = id_of(writer, PUBLIC_FILES, &old.sha256)?;
    let public = public.map(|id| writer.record(PUBLIC_FILES, id)).transpose()?.flatten();
    let public = public.unwrap_or_default();
    // Another record with the public file or with its original.
    let source = public.get(1).and_then(text_of);
    let same = [Some(old.sha256.clone()), source].into_iter().flatten();
    if let Some(id) = same.filter_map(|sha256| others.get(&(sha256, old.alt.clone()))).min() {
        return Ok((*id, false));
    }
    let file = public.into_iter().nth(2);
    let file = file.ok_or_else(|| damaged("a public file is missing"))?;
    let alt = if old.alt.is_empty() { Value::Null } else { Value::Str(old.alt.clone().into()) };
    let free = writer.record(FILES, id)?.is_none().then_some(id);
    let values = [Value::Null, file, alt];
    let id = writer.write_content(FILES, |w| w.insert(FILES, free, &values))?;
    Ok((id, true))
}

/// The SHA-256 of the file in a record and its `alt`, or nothing without a file.
fn file_and_alt(from: &mut impl Source, id: u64) -> Result<Option<(String, String)>> {
    let values = from.record(FILES, id)?.unwrap_or_default();
    let [_, Value::File(file), alt] = values.as_slice() else { return Ok(None) };
    Ok(Some((file.sha256_text(), text_of(alt).unwrap_or_default())))
}

/// Returns `true` when a publish of this record gives this file. It reads no file.
fn is_same(from: &mut impl Source, id: u64, public: &Picture) -> Result<bool> {
    let Some((sha256, alt)) = file_and_alt(from, id)? else { return Ok(false) };
    if alt != public.alt {
        return Ok(false);
    }
    if sha256 == public.sha256 {
        return Ok(true);
    }
    let Some(known) = id_of(from, PUBLIC_FILES, &public.sha256)? else { return Ok(false) };
    let known = from.record(PUBLIC_FILES, known)?.unwrap_or_default();
    Ok(known.get(1).and_then(text_of) == Some(sha256))
}

/// The files of a draft whose record has another file or another `alt` now than in a version. It is for a
/// client that can read the files, and empty for each other one.
pub(crate) fn changed_files(
    types: &mut Types,
    from: &mut impl Source,
    blocks: &[PublicBlock],
    media: &BTreeMap<u64, Picture>,
) -> Result<Vec<u64>> {
    if media.is_empty() || from.check_read(FILES).is_err() || from.check_read(PUBLIC_FILES).is_err()
    {
        return Ok(Vec::new());
    }
    let mut files = BTreeSet::new();
    for block in blocks {
        let kind = types.named(from, &block.kind)?.block;
        files.extend(files_in(&kind.definition.settings, &block.settings));
    }
    let mut changed = Vec::new();
    for (id, old) in media.iter().filter(|(id, _)| files.contains(id)) {
        if !is_same(from, *id, old)? {
            changed.push(*id);
        }
    }
    Ok(changed)
}

/// Deletes a record with its history.
fn purge(writer: &mut Writer<'_>, collection: &str, sha256: &str) -> Result<()> {
    match id_of(writer, collection, sha256)? {
        Some(id) => writer.write_content(collection, |w| w.purge(collection, id)),
        None => Ok(()),
    }
}
