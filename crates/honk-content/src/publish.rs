//! Versions of the site: what a publish takes, what it checks, and the way back.
//!
//! A published document has all that its page needs: the values, the SHA-256 of each type, and the
//! pictures. So nothing that an editor or a designer does later changes a page that is not in the list
//! of a publish. A document and a type with the same content have the same SHA-256, and are there one
//! time. The SHA-256 of a version is the one of the list of its documents, so it says exactly what
//! goes out.

use std::collections::{HashMap, HashSet};

use honk_core::{ErrorCode, InputError, Result, Timestamp, Value, Writer, sha256_text};
use serde_json::{Value as Json, json};

use crate::changes;
use crate::definition::wrong;
use crate::draft::{Batch, check_ids, to_text};
use crate::operation::{GoBack, Publish};
use crate::public::{Made, Ready, in_place, make};
use crate::store::{
    BLOCKS, DOCUMENTS, Draft, FILES, PUBLIC_FILES, PUBLISHED, SITE, SITE_ID, Source, TYPES,
    VERSIONS, missing,
};
use crate::values;
use crate::version::{Entry, Facts, Version, body, check_version, live, published};

/// The most bytes of the name of a version.
const MAX_LABEL: usize = 200;
/// The most names in an error or an answer.
const MAX_SHOWN: usize = 20;

impl Batch {
    pub(crate) fn publish(&mut self, writer: &mut Writer<'_>, change: &Publish) -> Result<Json> {
        for collection in [TYPES, DOCUMENTS, BLOCKS, FILES] {
            writer.check_read(collection)?;
        }
        let now = live(writer)?;
        if now != change.expected {
            return Err(other_version(now).into());
        }
        if change.sha256.is_none() && !self.is_dry_run {
            let hint = "run it with dry_run first, and send the sha256 of its answer";
            return Err(wrong("publish needs the sha256 of what goes out").hint(hint).into());
        }
        let label = change.label.as_deref().map(str::trim).filter(|label| !label.is_empty());
        if label.is_some_and(|label| label.len() > MAX_LABEL) {
            return Err(wrong(format!("a label has at most {MAX_LABEL} bytes")).into());
        }
        label.map(values::check_text).transpose()?;
        let listed = check_ids(&change.documents)?;
        let before = match now {
            Some(id) => Version::get(writer, id)?.documents,
            None => Vec::new(),
        };
        let mut entries: Vec<Entry> =
            before.iter().filter(|entry| !listed.contains(&entry.id)).cloned().collect();
        let (mut made, mut shown) = (HashMap::new(), Vec::new());
        for id in &change.documents {
            let old = before.iter().find(|entry| entry.id == *id);
            let draft = Draft::find(writer, *id)?;
            let path = draft.as_ref().and_then(|draft| draft.path.clone());
            let (Some(draft), Some(path)) = (draft, path) else {
                let old = old.ok_or_else(|| missing(format!("there is no document {id}")))?;
                shown.push(json!({ "document": id, "path": old.path, "change": "removed" }));
                continue;
            };
            let new =
                make(&mut self.types, writer, &draft).map_err(|error| in_place(error, &path))?;
            shown.push(match old {
                None => json!({ "document": id, "path": path, "change": "new", "blocks": new.facts.blocks }),
                Some(old) if old.sha256 == new.sha256 && old.path == path => {
                    json!({ "document": id, "path": path, "change": "same" })
                }
                Some(old) => {
                    let mut line = json!({ "document": id, "path": path, "change": "changed" });
                    if old.path != path {
                        line["path_before"] = old.path.as_str().into();
                    }
                    if old.sha256 != new.sha256 {
                        let old = body(writer, &old.sha256)?;
                        line["blocks"] = changes::between(&old.blocks, &new.body.blocks);
                        if old.types != new.body.types {
                            let names = new.body.types.iter();
                            let names = names.filter(|(name, sha)| old.types.get(*name) != Some(sha));
                            line["types"] = names.map(|(name, _)| Json::from(name.as_str())).collect();
                        }
                    }
                    line
                }
            });
            entries.push(Entry { id: *id, path, sha256: new.sha256.clone() });
            made.insert(new.sha256.clone(), new);
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let facts = made.iter().map(|(sha256, new)| (sha256.clone(), new.facts.clone())).collect();
        check_version(writer, &entries, &facts)?;
        let list = to_text(&entries)?;
        let sha256 = sha256_text(list.as_bytes());
        if change.sha256.as_ref().is_some_and(|expected| *expected != sha256) {
            let error = "a draft, a type or a picture changed after the dry run";
            let hint = "run it with dry_run again, and look at the changes";
            return Err(InputError::new(error).code(ErrorCode::RecordChanged).hint(hint).into());
        }
        let count = entries.len();
        for new in made.into_values() {
            self.save(writer, &new)?;
        }
        let values = [
            label.map_or(Value::Null, |label| Value::Str(label.into())),
            Value::Timestamp(Timestamp::now()),
            Value::Str(self.by.as_str().into()),
            Value::Str(sha256.as_str().into()),
            Value::Json(list.into()),
        ];
        let id = writer.write_content(VERSIONS, |w| w.insert(VERSIONS, None, &values))?;
        set_live(writer, id)?;
        let mut answer = json!({ "sha256": sha256, "documents": count, "changes": shown });
        if self.is_dry_run {
            let old = self.with_old_types(writer, &before, &listed)?;
            if !old.is_empty() {
                // A setting can be private now, and these pages still show it.
                answer["pages_with_old_types"] = old.into();
            }
        } else {
            answer["version"] = id.into();
        }
        Ok(answer)
    }

    /// The live documents that are not in the list and whose types changed since their publish.
    fn with_old_types(
        &mut self,
        writer: &mut Writer<'_>,
        live: &[Entry],
        listed: &HashSet<u64>,
    ) -> Result<Vec<Json>> {
        let mut now: HashMap<String, Option<String>> = HashMap::new();
        let mut old = Vec::new();
        for entry in live.iter().filter(|entry| !listed.contains(&entry.id)) {
            for (name, sha256) in body(writer, &entry.sha256)?.types {
                if !now.contains_key(&name) {
                    let found = self.types.find(writer, &name)?;
                    now.insert(name.clone(), found.map(|found| found.sha256));
                }
                if now.get(&name).is_some_and(|now| now.as_ref() != Some(&sha256)) {
                    old.push(json!({ "document": entry.id, "path": entry.path, "type": name }));
                    break;
                }
            }
            if old.len() == MAX_SHOWN {
                break;
            }
        }
        Ok(old)
    }

    /// Saves a document with its types and files. What is there already stays.
    fn save(&mut self, writer: &mut Writer<'_>, new: &Made) -> Result<()> {
        for (name, sha256) in &new.body.types {
            if published(writer, sha256)?.is_none() {
                let stored = self.types.named(writer, name)?;
                let text = to_text(&stored.block.definition)?;
                insert_published(writer, sha256, text, &Facts::default())?;
            }
        }
        for Ready { picture, source, file } in &new.files {
            let sha256 = Value::Str(picture.sha256.as_str().into());
            if writer.ids(PUBLIC_FILES, "sha256", &sha256)?.is_empty() {
                let ending = Value::Str(picture.ending.as_str().into());
                let size = |size: u32| Value::Int(size.into());
                let source = Value::Str(source.as_str().into());
                let file = Value::File(Box::new(file.clone()));
                let (width, height) = (size(picture.width), size(picture.height));
                let values = [sha256, source, file, ending, width, height];
                writer.write_content(PUBLIC_FILES, |w| w.insert(PUBLIC_FILES, None, &values))?;
            }
        }
        if published(writer, &new.sha256)?.is_none() {
            insert_published(writer, &new.sha256, new.text.clone(), &new.facts)?;
        }
        Ok(())
    }

    pub(crate) fn go_back(&mut self, writer: &mut Writer<'_>, change: &GoBack) -> Result<Json> {
        let now = live(writer)?;
        if now != Some(change.expected) {
            return Err(other_version(now).into());
        }
        let version = Version::get(writer, change.version)?;
        set_live(writer, version.id)?;
        Ok(json!({ "version": version.id, "sha256": version.sha256 }))
    }
}

fn set_live(writer: &mut Writer<'_>, version: u64) -> Result<()> {
    let values = [(0, Value::Int(version.cast_signed()))];
    writer.write_content(SITE, |w| w.update(SITE, SITE_ID, &values))
}

fn insert_published(
    writer: &mut Writer<'_>,
    sha256: &str,
    text: String,
    facts: &Facts,
) -> Result<()> {
    let facts = to_text(facts)?;
    let values = [Value::Str(sha256.into()), Value::Json(text.into()), Value::Json(facts.into())];
    writer.write_content(PUBLISHED, |w| w.insert(PUBLISHED, None, &values)).map(drop)
}

fn other_version(now: Option<u64>) -> InputError {
    let now = now.map_or("none yet".to_owned(), |id| id.to_string());
    InputError::new(format!("visitors see another version now: {now}"))
        .code(ErrorCode::RecordChanged)
        .hint("read the list of the versions, and look at the changes again")
}
