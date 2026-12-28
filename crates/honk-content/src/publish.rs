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
use crate::public::{Made, Ready, in_place, make, text_of_body};
use crate::store::{
    Draft, FACTS, PUBLIC_FILES, PUBLISHED, SITE, SITE_ID, Source, VERSIONS, missing,
};
use crate::values;
use crate::version::{Entry, Version, body, check_version, facts, id_of, live};

/// The most bytes of the name of a version.
const MAX_LABEL: usize = 200;
/// The most names in an error or an answer.
const MAX_SHOWN: usize = 20;
/// The most documents of versions that a dry run looks at for removed pages.
const MAX_ENTRIES: usize = 200_000;

impl Batch {
    pub(crate) fn publish(&mut self, writer: &mut Writer<'_>, change: &Publish) -> Result<Json> {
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
        let mut listed = check_ids(&change.documents)?;
        if let Some(id) = check_ids(&change.remove)?.iter().find(|id| listed.contains(id)) {
            return Err(wrong(format!("document {id} is in documents and in remove")).into());
        }
        listed.extend(&change.remove);
        let before = match now {
            Some(id) => Version::get(writer, id)?.documents,
            None => Vec::new(),
        };
        let mut entries: Vec<Entry> =
            before.iter().filter(|entry| !listed.contains(&entry.id)).cloned().collect();
        let live_ones: HashMap<u64, &Entry> =
            before.iter().map(|entry| (entry.id, entry)).collect();
        let (mut made, mut shown) = (HashMap::new(), Vec::new());
        // People remove a page mostly after a mistake, and these versions still show it.
        let mut still_in = match self.is_dry_run {
            true => versions_with(writer, &change.remove)?,
            false => HashMap::new(),
        };
        for id in &change.remove {
            let old = live_ones.get(id);
            let old = old.ok_or_else(|| missing(format!("document {id} is not on the site")))?;
            let mut line = json!({ "document": id, "path": old.path, "change": "removed" });
            if let Some(versions) = still_in.remove(id) {
                line["still_in"] = versions.into();
            }
            shown.push(line);
        }
        for id in &change.documents {
            let old = live_ones.get(id).copied();
            let draft = Draft::find(writer, *id)?;
            let path = draft.as_ref().and_then(|draft| draft.path.clone());
            let (Some(draft), Some(path)) = (draft, path) else {
                let old = old.ok_or_else(|| missing(format!("there is no document {id}")))?;
                shown.push(json!({ "document": id, "path": old.path, "change": "removed" }));
                continue;
            };
            let new =
                make(&mut self.types, writer, &draft).map_err(|error| in_place(error, &path))?;
            let mut line = match old {
                None => {
                    json!({ "document": id, "path": path, "change": "new", "block_count": new.facts.cost.blocks })
                }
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
                        line["changed_blocks"] =
                            changes::between(&old.blocks, new.document.blocks());
                        let media = new.changed_files(&old.media);
                        if !media.is_empty() {
                            line["media"] = media.into();
                        }
                        if old.types != new.facts.types {
                            let names = new.facts.types.iter();
                            let names =
                                names.filter(|(name, sha)| old.types.get(*name) != Some(sha));
                            line["changed_types"] =
                                names.map(|(name, _)| Json::from(name.as_str())).collect();
                        }
                    }
                    line
                }
            };
            let others = new.others(old.map(|old| old.sha256.as_str()), writer)?;
            if !others.is_empty() {
                line["files_as_uploaded"] = others.into();
            }
            shown.push(line);
            entries.push(Entry { id: *id, path, sha256: new.sha256.clone() });
            // One request can have many documents, so only the facts stay in the memory. After an error
            // later, nothing of the transaction is saved.
            self.save(writer, &new)?;
            made.insert(new.sha256, new.facts);
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        check_version(writer, &entries, &made)?;
        let list = to_text(&entries)?;
        let sha256 = sha256_text(list.as_bytes());
        if change.sha256.as_ref().is_some_and(|expected| *expected != sha256) {
            let error = "a draft, a type or a picture changed after the dry run";
            let hint = "run it with dry_run again, and look at the changes";
            return Err(InputError::new(error).code(ErrorCode::RecordChanged).hint(hint).into());
        }
        let count = entries.len();
        let values = [
            label.map_or(Value::Null, |label| Value::Str(label.into())),
            Value::Timestamp(Timestamp::now()),
            Value::Str(self.by.as_str().into()),
            Value::Str(sha256.as_str().into()),
            Value::Json(list.into()),
        ];
        let id = writer.write_content(VERSIONS, |w| w.insert(VERSIONS, None, &values))?;
        set_live(writer, id)?;
        let mut answer = json!({ "sha256": sha256, "document_count": count, "changes": shown });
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
            for (name, sha256) in facts(writer, &entry.sha256)?.types {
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

    /// Saves a document with its types. Its files are there already. What is there already stays.
    fn save(&mut self, writer: &mut Writer<'_>, new: &Made) -> Result<()> {
        for (name, sha256) in &new.facts.types {
            if id_of(writer, PUBLISHED, sha256)?.is_none() {
                let stored = self.types.named(writer, name)?;
                let text = to_text(&stored.block.definition)?;
                insert(writer, PUBLISHED, sha256, text)?;
            }
        }
        if id_of(writer, PUBLISHED, &new.sha256)?.is_none() {
            let text = text_of_body(&new.facts.types, &new.document)?;
            insert(writer, PUBLISHED, &new.sha256, text)?;
            insert(writer, FACTS, &new.sha256, to_text(&new.facts)?)?;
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

/// For each document, which of the last versions have it, the newest first. It reads each version one time,
/// so many documents cost nearly the same as one. `erase_version` removes a version for ever.
fn versions_with(writer: &mut Writer<'_>, documents: &[u64]) -> Result<HashMap<u64, Vec<u64>>> {
    let mut found: HashMap<u64, Vec<u64>> = documents.iter().map(|id| (*id, Vec::new())).collect();
    if found.is_empty() {
        return Ok(found);
    }
    let mut seen = 0;
    for id in writer.all(VERSIONS)?.into_iter().rev().take(MAX_SHOWN) {
        writer.look()?;
        let version = Version::get(writer, id)?;
        for entry in &version.documents {
            if let Some(versions) = found.get_mut(&entry.id) {
                versions.push(id);
            }
        }
        seen += version.documents.len();
        if seen > MAX_ENTRIES {
            break;
        }
    }
    Ok(found)
}

/// Saves a file for the site. What is there already stays.
pub(crate) fn save_file(writer: &mut Writer<'_>, new: &Ready) -> Result<()> {
    let Ready { picture, source, file } = new;
    if id_of(writer, PUBLIC_FILES, &picture.sha256)?.is_some() {
        return Ok(());
    }
    let text = |text: &str| Value::Str(text.to_owned().into());
    let size = |size: u32| Value::Int(size.into());
    let values = [
        text(&picture.sha256),
        text(source),
        Value::File(Box::new(file.clone())),
        text(&picture.ending),
        size(picture.width),
        size(picture.height),
    ];
    writer.write_content(PUBLIC_FILES, |w| w.insert(PUBLIC_FILES, None, &values)).map(drop)
}

fn set_live(writer: &mut Writer<'_>, version: u64) -> Result<()> {
    let values = [(0, Value::Int(version.cast_signed()))];
    writer.write_content(SITE, |w| w.update(SITE, SITE_ID, &values))
}

fn insert(writer: &mut Writer<'_>, collection: &str, sha256: &str, text: String) -> Result<()> {
    let values = [Value::Str(sha256.into()), Value::Json(text.into())];
    writer.write_content(collection, |w| w.insert(collection, None, &values)).map(drop)
}

fn other_version(now: Option<u64>) -> InputError {
    let now = now.map_or("none yet".to_owned(), |id| id.to_string());
    InputError::new(format!("visitors see another version now: {now}"))
        .code(ErrorCode::RecordChanged)
        .hint("read the list of the versions, and look at the changes again")
}
