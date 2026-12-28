//! The operations on drafts. Together they keep these rules, whatever a client sends:
//!
//! 1. The blocks of a document are one tree with at most [`MAX_LEVELS`] levels and [`MAX_BLOCKS`]
//!    blocks.
//! 2. Each block is in a slot of its parent, and the slot accepts it.
//! 3. No two blocks in a slot have the same rank.
//! 4. The values fit the type.
//! 5. [`USES`] has the files of each block, see [`crate::uses`].
//! 6. The `size` of a document is the memory for the values of its blocks, and at most [`MAX_VALUES`].
//!
//! Why 1 holds: an insert adds leaves, a delete removes complete subtrees, and a move of `b` into `p`
//! makes a circle exactly when `b` is on the way from `p` to the root. `Batch::place` walks this way.
//!
//! **No lost change.** Each request adds one to the revision of a document, and all blocks that it
//! touches get this number. A client sends the revision that it read as `seen`. A block with a higher
//! one changed after that, and the operation is refused. The number never goes back: a deleted document
//! keeps it, see [`crate::store::DOCUMENTS`].

use std::collections::{HashMap, HashSet};

use honk_core::{ErrorCode, InputError, Result, Value, Writer};
use serde_json::{Map, Value as Json, json};

use crate::cost::{MAX_BLOCKS, MAX_VALUES, memory_of, too_many_values};
use crate::definition::{BlockType, Kind, Setting, find, wrong};
use crate::operation::{
    AddBlocks, AddDocument, DeleteBlock, DeleteDocument, MoveBlock, MoveDocument, NewBlock,
    Operation, SetBlock,
};
use crate::path::check_path;
use crate::place::{GAP, Place, check_root, check_slot, delete_all, height, subtree, too_deep};
use crate::store::{
    BLOCKS, Block, DOCUMENTS, Draft, MAX_LEVELS, Source, StoredType, Types, USES, field, text_of,
};
use crate::uses::{self, can_use_files, files_in};
use crate::values;

/// The operations of one request.
#[derive(Debug, Default)]
pub struct Batch {
    pub(crate) types: Types,
    /// For each document that this request changed: its revision before and now.
    revisions: HashMap<u64, (u64, u64)>,
    /// The number of blocks of each document that got new ones in this request.
    counts: HashMap<u64, usize>,
    /// The size of each document that got other values in this request.
    sizes: HashMap<u64, usize>,
    /// The new blocks with a name.
    pub(crate) names: HashMap<String, u64>,
    /// The new documents with a name.
    pub(crate) documents: HashMap<String, u64>,
    /// The ones of the operation that runs now.
    pub(crate) last_names: Map<String, Json>,
    /// The name of the client, for the versions.
    pub(crate) by: String,
    /// Nothing is saved, so a publish needs no SHA-256.
    pub(crate) is_dry_run: bool,
}

impl Batch {
    /// Begins a request of the client with this name.
    pub fn new(by: &str, is_dry_run: bool) -> Self {
        Self { by: by.to_owned(), is_dry_run, ..Self::default() }
    }

    /// Runs one operation. The result is for the client. After an error, the transaction must not be
    /// saved.
    pub fn run(&mut self, writer: &mut Writer<'_>, operation: &Operation) -> Result<Json> {
        if !writer.catalog().has_content() {
            return Err(uses::no_content()
                .hint("the owner can make it with honk content create")
                .into());
        }
        if !writer.content_has(USES) {
            let error = InputError::new("an earlier version of HonkDB made this website content");
            let hint = "the owner must run honk content upgrade one time";
            return Err(error.code(ErrorCode::ContentIsOld).hint(hint).into());
        }
        for collection in operation.reads() {
            writer.check_read(collection)?;
        }
        match operation {
            Operation::SetType(new) => self.set_type(writer, new),
            Operation::DeleteType(old) => self.delete_type(writer, old),
            Operation::AddDocument(new) => self.add_document(writer, new),
            Operation::MoveDocument(change) => self.move_document(writer, change),
            Operation::DeleteDocument(old) => self.delete_document(writer, old),
            Operation::AddBlocks(new) => self.add_blocks(writer, new),
            Operation::SetBlock(change) => self.set_block(writer, change),
            Operation::MoveBlock(change) => self.move_block(writer, change),
            Operation::DeleteBlock(old) => self.delete_block(writer, old),
            Operation::RestoreDocument(change) => self.restore_document(writer, change),
            Operation::Publish(change) => self.publish(writer, change),
            Operation::GoBack(change) => self.go_back(writer, change),
            Operation::EraseVersion(old) => self.erase_version(writer, old),
        }
    }

    /// The new revision of a document. The first change of this request adds one.
    ///
    /// It also saves the new size, so [`Batch::resize`] comes before it.
    pub(crate) fn touch(&mut self, writer: &mut Writer<'_>, document: u64) -> Result<u64> {
        let draft = Draft::find(writer, document)?;
        let draft = draft.ok_or_else(|| crate::store::damaged("a document is missing"))?;
        let size = self.sizes.get(&document).copied().unwrap_or(draft.size);
        let revision = match self.revisions.get(&document) {
            Some((_, revision)) => *revision,
            None => draft.revision + 1,
        };
        if (revision, size) != (draft.revision, draft.size) {
            let size = i64::try_from(size).unwrap_or(i64::MAX);
            let values = [(1, Value::Int(revision.cast_signed())), (2, Value::Int(size))];
            writer.write_content(DOCUMENTS, |w| w.update(DOCUMENTS, document, &values))?;
        }
        self.revisions.entry(document).or_insert((draft.revision, revision));
        Ok(revision)
    }

    /// Counts new values of a document in place of old ones. Only a larger document can be too large, so
    /// it can always become smaller. [`Batch::touch`] must follow.
    pub(crate) fn resize(
        &mut self,
        writer: &mut Writer<'_>,
        document: u64,
        (old, new): (usize, usize),
    ) -> Result<()> {
        let before = match self.sizes.get(&document) {
            Some(size) => *size,
            None => Draft::find(writer, document)?.map_or(0, |draft| draft.size),
        };
        let size = (before + new).saturating_sub(old);
        if new > old && size > MAX_VALUES {
            return Err(too_many_values("document").into());
        }
        self.sizes.insert(document, size);
        Ok(())
    }

    /// Fails when a block changed after the client read it. A change of the same request is no reason,
    /// because the client knows it.
    pub(crate) fn check_seen(&self, block: &Block, seen: Option<u64>) -> Result<()> {
        let now = self.revisions.get(&block.document).map(|(_, now)| *now);
        let is_own = now == Some(block.revision);
        if is_own || seen.is_some_and(|seen| block.revision <= seen) {
            return Ok(());
        }
        let Some(seen) = seen else {
            let hint = "read the block, and send the revision of its document in seen";
            return Err(wrong(format!("block {} needs seen", block.id)).hint(hint).into());
        };
        let error = format!("block {} changed after revision {seen}", block.id);
        Err(changed(&error).into())
    }

    /// Nobody could read this document before this request, so no `seen` is too old for it.
    pub(crate) fn is_new(&mut self, document: u64, revision: u64) {
        self.revisions.insert(document, (0, revision));
    }

    pub(crate) fn forget_count(&mut self, document: u64) {
        self.counts.remove(&document);
    }

    pub(crate) fn check_draft(&self, draft: &Draft, seen: u64) -> Result<()> {
        // The change of another client can be older than the first one of this request.
        let revision = self.revisions.get(&draft.id).map_or(draft.revision, |(before, _)| *before);
        if revision <= seen {
            return Ok(());
        }
        let error = format!("document {} changed after revision {seen}", draft.id);
        Err(changed(&error).into())
    }

    fn add_document(&mut self, writer: &mut Writer<'_>, new: &AddDocument) -> Result<Json> {
        check_path(&new.path)?;
        self.check_free(writer, &new.path)?;
        let kind = self.types.named(writer, &new.block.kind)?;
        check_root(&kind.block)?;
        if height(&new.block) > MAX_LEVELS {
            return Err(too_deep().into());
        }
        let values = [Value::Str(new.path.as_str().into()), Value::Int(1), Value::Int(0)];
        let id = writer.write_content(DOCUMENTS, |w| w.insert(DOCUMENTS, None, &values))?;
        self.is_new(id, 1);
        let mut added = Vec::new();
        self.insert(writer, id, None, &new.block, 1, &mut added)?;
        self.touch(writer, id)?;
        if let Some(name) = &new.name {
            self.name_document(name, id)?;
        }
        let answer = json!({ "document": id, "path": new.path, "revision": 1, "blocks": added });
        Ok(self.with_names(answer))
    }

    fn check_free(&self, writer: &mut Writer<'_>, path: &str) -> Result<()> {
        match Draft::at(writer, path)? {
            Some(other) => {
                let error = format!("document {} has the path '{path}' already", other.id);
                Err(InputError::new(error).code(ErrorCode::NotUnique).into())
            }
            None => Ok(()),
        }
    }

    fn move_document(&mut self, writer: &mut Writer<'_>, change: &MoveDocument) -> Result<Json> {
        check_path(&change.path)?;
        let draft = Draft::get(writer, change.document)?;
        self.check_draft(&draft, change.seen)?;
        if draft.path.as_ref() != Some(&change.path) {
            self.check_free(writer, &change.path)?;
            let values = [(0, Value::Str(change.path.as_str().into()))];
            writer.write_content(DOCUMENTS, |w| w.update(DOCUMENTS, draft.id, &values))?;
        }
        let revision = self.touch(writer, draft.id)?;
        Ok(json!({ "document": draft.id, "path": change.path, "revision": revision }))
    }

    fn delete_document(&mut self, writer: &mut Writer<'_>, old: &DeleteDocument) -> Result<Json> {
        let draft = Draft::get(writer, old.document)?;
        self.check_draft(&draft, old.seen)?;
        let blocks = draft.blocks(writer)?;
        self.sizes.insert(draft.id, 0);
        // The document stays without its path, so its revision never starts again.
        let revision = self.touch(writer, draft.id)?;
        writer.write_content(DOCUMENTS, |w| w.update(DOCUMENTS, draft.id, &[(0, Value::Null)]))?;
        delete_all(writer, &blocks)?;
        self.counts.remove(&draft.id);
        Ok(json!({ "document": draft.id, "revision": revision, "deleted": blocks.len() }))
    }

    fn add_blocks(&mut self, writer: &mut Writer<'_>, new: &AddBlocks) -> Result<Json> {
        if new.blocks.is_empty() {
            return Err(wrong("blocks needs at least one block").into());
        }
        let mut kinds = Vec::with_capacity(new.blocks.len());
        for block in &new.blocks {
            kinds.push(self.types.named(writer, &block.kind)?.block);
        }
        let levels = new.blocks.iter().map(height).max().unwrap_or(0);
        let (place, ranks) = self.place(writer, &new.at, &kinds, None, levels)?;
        let document = place.parent.document;
        let revision = self.touch(writer, document)?;
        let mut added = Vec::new();
        for (block, rank) in new.blocks.iter().zip(ranks) {
            let place = Place { rank, ..place.clone() };
            self.insert(writer, document, Some(&place), block, revision, &mut added)?;
        }
        self.touch(writer, document)?;
        let answer = json!({ "document": document, "revision": revision, "blocks": added });
        Ok(self.with_names(answer))
    }

    /// Adds a block with the ones in it. The levels here come from the request, and the parser of JSON
    /// has a limit for them.
    fn insert(
        &mut self,
        writer: &mut Writer<'_>,
        document: u64,
        place: Option<&Place>,
        new: &NewBlock,
        revision: u64,
        added: &mut Vec<u64>,
    ) -> Result<u64> {
        let kind = self.types.named(writer, &new.kind)?;
        let count = match self.counts.get(&document) {
            Some(count) => *count,
            None => writer.ids(BLOCKS, "document", &Value::Int(document.cast_signed()))?.len(),
        };
        self.counts.insert(document, count + 1);
        if count >= MAX_BLOCKS {
            let error = format!("a document has at most {MAX_BLOCKS} blocks");
            return Err(wrong(error).hint("divide it into several documents").into());
        }
        let settings = self.with_ids(&kind.block.definition.settings, &new.settings);
        let settings = self.check_values(writer, &kind.block, &settings)?;
        self.resize(writer, document, (0, memory_of(&settings)))?;
        let mut words = String::new();
        values::words(&kind.block.definition.settings, &settings, &mut words);
        let parent = place.map(|place| place.parent.id);
        let values = [
            Value::Int(document.cast_signed()),
            parent.map_or(Value::Null, |parent| Value::Int(parent.cast_signed())),
            place.map_or(Value::Null, |place| Value::Str(place.slot.as_str().into())),
            Value::Int(place.map_or(0, |place| place.rank)),
            Value::Int(kind.id.cast_signed()),
            Value::Int(revision.cast_signed()),
            Value::Json(to_text(&settings)?.into()),
            Value::Str(words.into()),
        ];
        let id = writer.write_content(BLOCKS, |w| w.insert(BLOCKS, None, &values))?;
        added.push(id);
        if can_use_files(&kind.block.definition.settings) {
            uses::save(writer, id, &files_in(&kind.block.definition.settings, &settings), true)?;
        }
        if let Some(name) = &new.name {
            self.name(name, id)?;
        }
        if new.slots.is_empty() {
            return Ok(id);
        }
        let block = Block::get(writer, id)?;
        for (slot, children) in &new.slots {
            for (i, child) in children.iter().enumerate() {
                let inner = self.types.named(writer, &child.kind)?;
                check_slot(&kind.block, slot, &inner.block, i + 1)?;
                let rank = i64::try_from(i).map_or(i64::MAX, |i| i.saturating_mul(GAP));
                let place = Place { parent: block.clone(), slot: slot.clone(), rank };
                self.insert(writer, document, Some(&place), child, revision, added)?;
            }
        }
        Ok(id)
    }

    /// Checks new values, also that each picture and each document is there.
    pub(crate) fn check_values(
        &mut self,
        writer: &mut Writer<'_>,
        kind: &BlockType,
        settings: &Map<String, Json>,
    ) -> Result<Map<String, Json>> {
        // An error of the database is not one of the input, so it goes around the check.
        let mut failed = None;
        let mut look = |setting: &Setting, id: u64| {
            let found = self.look(writer, setting, id);
            found.unwrap_or_else(|error| {
                failed = Some(error);
                Ok(())
            })
        };
        let checked = values::check(&kind.definition.settings, settings, &mut look);
        if let Some(error) = failed {
            return Err(error);
        }
        let checked =
            checked.map_err(|error| error.context(format_args!("type '{}'", kind.name)))?;
        let size = to_text(&checked)?.len();
        if size > values::MAX_SETTINGS {
            let error = format!("a block has at most {} KB of values", values::MAX_SETTINGS >> 10);
            return Err(wrong(error).hint("divide it into several blocks").into());
        }
        Ok(checked)
    }

    fn look(
        &mut self,
        writer: &mut Writer<'_>,
        setting: &Setting,
        id: u64,
    ) -> Result<std::result::Result<(), InputError>> {
        if matches!(setting.kind, Kind::Media | Kind::File) {
            return match uses::check_file(writer, id) {
                Err(honk_core::Error::Input(error)) => Ok(Err(error)),
                other => other.map(Ok),
            };
        }
        let draft = match Draft::get(writer, id) {
            Err(honk_core::Error::Input(error)) => return Ok(Err(error)),
            other => other?,
        };
        if setting.accepts.is_empty() {
            return Ok(Ok(()));
        }
        let kind = self.root(writer, &draft)?;
        if setting.accepts.contains(&kind.block.name) {
            return Ok(Ok(()));
        }
        let error = format!("document {id} has the type '{}'", kind.block.name);
        Ok(Err(wrong(error).hint(format!("permitted: {}", setting.accepts.join(", ")))))
    }

    /// The type of a document.
    pub(crate) fn root(&mut self, from: &mut impl Source, draft: &Draft) -> Result<StoredType> {
        let first = draft.first(from)?;
        self.types.get(from, first.kind)
    }

    fn set_block(&mut self, writer: &mut Writer<'_>, change: &SetBlock) -> Result<Json> {
        let block = Block::get(writer, self.id_of(&change.block)?)?;
        self.check_seen(&block, change.seen)?;
        let kind = self.types.get(writer, block.kind)?;
        let settings = &kind.block.definition.settings;
        let changes = self.with_ids(settings, &change.settings);
        let mut new = known(settings, &block.settings);
        for (name, value) in changes.iter() {
            find(settings, name).map_err(|e| e.context(format_args!("block {}", block.id)))?;
            // Null removes the value.
            new.insert(name.clone(), value.clone());
        }
        // A document that is gone must not stop the change of a text, so only new values look for it.
        let only: Vec<Setting> = settings
            .iter()
            .filter(|setting| changes.contains_key(&setting.name))
            .cloned()
            .collect();
        let part = BlockType {
            definition: crate::Definition { settings: only, ..Default::default() },
            name: kind.block.name.clone(),
            template: None,
        };
        self.check_values(writer, &part, &changes)?;
        let new = values::check(settings, &new, &mut |_, _| Ok(()))
            .map_err(|error| error.context(format_args!("block {}", block.id)))?;
        if new == block.settings {
            let draft = Draft::get(writer, block.document)?;
            return Ok(json!({ "block": block.id, "revision": draft.revision, "changed": false }));
        }
        self.resize(writer, block.document, (memory_of(&block.settings), memory_of(&new)))?;
        let revision = self.touch(writer, block.document)?;
        let changes = values_of(settings, &new, revision)?;
        writer.write_content(BLOCKS, |w| w.update(BLOCKS, block.id, &changes))?;
        if can_use_files(settings) {
            uses::save(writer, block.id, &files_in(settings, &new), false)?;
        }
        Ok(json!({ "block": block.id, "revision": revision, "changed": true }))
    }

    fn move_block(&mut self, writer: &mut Writer<'_>, change: &MoveBlock) -> Result<Json> {
        let block = Block::get(writer, self.id_of(&change.block)?)?;
        self.check_seen(&block, change.seen)?;
        if block.parent.is_none() {
            let error = "the first block of a document cannot move";
            return Err(wrong(error).hint("move_document gives the document another path").into());
        }
        let kind = self.types.get(writer, block.kind)?;
        let (below, levels) = subtree(writer, &block)?;
        debug_assert!(!below.is_empty());
        let kinds = [kind.block];
        let (place, ranks) = self.place(writer, &change.at, &kinds, Some(&block), levels)?;
        let revision = self.touch(writer, block.document)?;
        let changes = [
            (field::PARENT, Value::Int(place.parent.id.cast_signed())),
            (field::SLOT, Value::Str(place.slot.into())),
            (field::RANK, Value::Int(ranks.first().copied().unwrap_or(place.rank))),
            (field::REVISION, Value::Int(revision.cast_signed())),
        ];
        writer.write_content(BLOCKS, |w| w.update(BLOCKS, block.id, &changes))?;
        Ok(json!({ "block": block.id, "revision": revision }))
    }

    fn delete_block(&mut self, writer: &mut Writer<'_>, old: &DeleteBlock) -> Result<Json> {
        let block = Block::get(writer, self.id_of(&old.block)?)?;
        if block.parent.is_none() {
            let error = "the first block of a document cannot go away alone";
            return Err(wrong(error).hint("delete the document with delete_document").into());
        }
        let (blocks, _) = subtree(writer, &block)?;
        // Somebody can have written into the block, and this text would go away unread.
        blocks.iter().try_for_each(|block| self.check_seen(block, old.seen))?;
        let size = blocks.iter().map(|block| memory_of(&block.settings)).sum();
        self.resize(writer, block.document, (size, 0))?;
        let revision = self.touch(writer, block.document)?;
        delete_all(writer, &blocks)?;
        self.counts.remove(&block.document);
        Ok(json!({ "block": block.id, "revision": revision, "deleted": blocks.len() }))
    }
}

/// The values that the type has a setting for.
pub(crate) fn known(settings: &[Setting], values: &Map<String, Json>) -> Map<String, Json> {
    let is_known = |name: &String| settings.iter().any(|setting| setting.name == *name);
    values.iter().filter(|(name, _)| is_known(name)).map(|(n, v)| (n.clone(), v.clone())).collect()
}

/// The changes of a record for new values.
pub(crate) fn values_of(
    settings: &[Setting],
    values: &Map<String, Json>,
    revision: u64,
) -> Result<[(usize, Value<'static>); 3]> {
    let mut words = String::new();
    values::words(settings, values, &mut words);
    Ok([
        (field::REVISION, Value::Int(revision.cast_signed())),
        (field::SETTINGS, Value::Json(to_text(values)?.into())),
        (field::TEXT, Value::Str(words.into())),
    ])
}

pub(crate) fn to_text(value: &impl serde::Serialize) -> Result<String> {
    let text = serde_json::to_string(value);
    Ok(text.map_err(|error| InputError::new(format!("this is no JSON: {error}")))?)
}

pub(crate) fn changed(message: &str) -> InputError {
    InputError::new(message)
        .code(ErrorCode::RecordChanged)
        .hint("read it again, and send the new revision in seen")
}

/// The ids that are there twice, or not at all.
pub(crate) fn check_ids(ids: &[u64]) -> std::result::Result<HashSet<u64>, InputError> {
    let set: HashSet<u64> = ids.iter().copied().collect();
    if set.len() == ids.len() { Ok(set) } else { Err(wrong("an id is there twice")) }
}

/// The name of a document for an answer.
pub(crate) fn name_of(values: Option<&Value<'_>>) -> String {
    values.and_then(text_of).unwrap_or_default()
}
