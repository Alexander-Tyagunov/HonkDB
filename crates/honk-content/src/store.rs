//! The collections of the content, and how its records become values of this crate.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

use honk_core::{
    CONTENT_BLOCKS, CONTENT_USES, Database, ErrorCode, Field, File, InputError, Protection,
    QueryOptions, Result, Snapshot, Type, Value, Values, Writer, cut,
};
use serde_json::{Map, Value as Json};

use crate::definition::BlockType;
use crate::public::Ready;
use crate::publish::save_file;

/// The types of the website.
pub const TYPES: &str = "content_types";
/// The documents. A deleted one stays without a path, so its revision never starts again.
pub const DOCUMENTS: &str = "content_documents";
/// The blocks of the drafts.
pub const BLOCKS: &str = CONTENT_BLOCKS;
/// The pictures and fonts for the editors. Its records are normal ones.
pub const FILES: &str = "content_media";
/// The files that the blocks of the drafts use, see [`crate::uses`].
pub const USES: &str = CONTENT_USES;
/// The published documents and types, by their SHA-256.
pub const PUBLISHED: &str = "content_published";
/// A few numbers about each published document. A publish looks at the ones of the whole site, and does
/// not have to read the documents.
pub const FACTS: &str = "content_facts";
/// The published pictures and fonts.
pub const PUBLIC_FILES: &str = "content_public_media";
/// The versions of the site.
pub const VERSIONS: &str = "content_versions";
/// One record: the version that visitors see.
pub const SITE: &str = "content_site";
/// The id of the record in [`SITE`].
pub(crate) const SITE_ID: u64 = 1;

/// The most levels of blocks in a document.
pub const MAX_LEVELS: usize = 64;

fn link(name: &str, to: &str) -> Field {
    Field::new(name, Type::Link(to.to_owned()))
}

fn text(name: &str) -> Field {
    Field::new(name, Type::String)
}

fn int(name: &str) -> Field {
    Field::new(name, Type::Int)
}

fn json(name: &str) -> Field {
    Field::new(name, Type::Json)
}

fn unique(name: &str) -> Field {
    Field { unique: true, ..text(name) }
}

fn collections() -> [(&'static str, Vec<Field>); 10] {
    let site = vec![link("live", VERSIONS)];
    [
        (TYPES, vec![unique("name"), text("sha256"), json("definition")]),
        (DOCUMENTS, vec![unique("path"), int("revision"), int("size")]),
        (
            BLOCKS,
            vec![
                link("document", DOCUMENTS),
                link("parent", BLOCKS),
                text("slot"),
                int("rank"),
                link("type", TYPES),
                int("revision"),
                json("settings"),
                text("text"),
            ],
        ),
        (FILES, vec![unique("name"), Field::new("file", Type::File), text("alt")]),
        (USES, uses()),
        (PUBLISHED, vec![unique("sha256"), json("body")]),
        (FACTS, vec![unique("sha256"), json("facts")]),
        (
            PUBLIC_FILES,
            vec![
                unique("sha256"),
                text("source").indexed(),
                Field::new("file", Type::File),
                text("ending"),
                int("width"),
                int("height"),
            ],
        ),
        (
            VERSIONS,
            vec![
                text("label"),
                Field::new("created", Type::Timestamp),
                text("by"),
                text("sha256").indexed(),
                json("documents"),
            ],
        ),
        (SITE, site),
    ]
}

fn uses() -> Vec<Field> {
    vec![link("block", BLOCKS), link("media", FILES)]
}

/// Adds the one collection that the content of HonkDB 0.3.0 does not have.
pub(crate) fn create_uses(writer: &mut Writer<'_>) -> Result<()> {
    writer.create_content(USES, uses(), Protection::Records)
}

/// Makes the collections of the content. Only the owner can do it.
pub fn create(writer: &mut Writer<'_>) -> Result<()> {
    // Another client does not learn if there is content.
    writer.check_content_owner()?;
    if writer.catalog().has_content() {
        let error = InputError::new("the database has website content already");
        return Err(error.code(ErrorCode::ContentExists).into());
    }
    for (name, fields) in collections() {
        let protection = if name == FILES { Protection::Schema } else { Protection::Records };
        writer.create_content(name, fields, protection)?;
    }
    writer.write_content(SITE, |w| w.insert(SITE, Some(SITE_ID), &[Value::Null]))?;
    Ok(())
}

/// Makes a new database with the collections, for a test or a program.
pub fn create_in(db: &Database) -> Result<()> {
    let mut writer = db.write()?;
    create(&mut writer)?;
    writer.commit()
}

pub(crate) fn missing(message: impl Into<String>) -> InputError {
    InputError::new(message).code(ErrorCode::RecordNotFound)
}

pub(crate) fn damaged(what: &str) -> InputError {
    InputError::new(format!("the website content is damaged: {what}")).hint("run honk check")
}

/// Where the records come from: the last commit, or a transaction with its changes until now.
pub(crate) trait Source {
    /// Fails when the client cannot read all records of a collection.
    fn check_read(&self, collection: &str) -> Result<()>;
    fn record(&mut self, collection: &str, id: u64) -> Result<Option<Values>>;
    fn ids(&mut self, collection: &str, field: &str, value: &Value<'_>) -> Result<Vec<u64>>;
    /// The ids of all records.
    fn all(&mut self, collection: &str) -> Result<Vec<u64>>;
    fn file(&mut self, file: &File) -> Result<Vec<u8>>;
    /// Fails when nobody waits for the answer any more, or when its time is over. A long loop calls it.
    fn look(&self) -> Result<()>;
    /// Saves a new file for the site, when this is a transaction.
    fn keep(&mut self, _file: &Ready) -> Result<()> {
        Ok(())
    }
}

impl Source for Writer<'_> {
    fn check_read(&self, collection: &str) -> Result<()> {
        self.check_content_right(collection, false)
    }

    fn record(&mut self, collection: &str, id: u64) -> Result<Option<Values>> {
        self.content_record(collection, id)
    }

    fn ids(&mut self, collection: &str, field: &str, value: &Value<'_>) -> Result<Vec<u64>> {
        self.content_ids(collection, field, value)
    }

    fn all(&mut self, collection: &str) -> Result<Vec<u64>> {
        self.all_content_ids(collection)
    }

    fn file(&mut self, file: &File) -> Result<Vec<u8>> {
        self.content_file(file)
    }

    fn look(&self) -> Result<()> {
        self.check_work()?;
        self.check_stop()
    }

    fn keep(&mut self, file: &Ready) -> Result<()> {
        save_file(self, file)
    }
}

/// The last commit, for one answer with a limit for its time.
pub(crate) struct View<'a> {
    pub snapshot: &'a Snapshot,
    /// With the start of its time.
    pub options: &'a QueryOptions,
    reads: Cell<u32>,
}

impl<'a> View<'a> {
    pub(crate) fn new(snapshot: &'a Snapshot, options: &'a QueryOptions) -> Self {
        Self { snapshot, options, reads: Cell::new(0) }
    }

    /// A look at the clock costs more than a small record, so most reads skip it.
    fn step(&self) -> Result<()> {
        self.reads.set(self.reads.get().wrapping_add(1));
        if self.reads.get().is_multiple_of(64) { self.look() } else { Ok(()) }
    }
}

impl Source for View<'_> {
    fn check_read(&self, collection: &str) -> Result<()> {
        self.snapshot.check_read(collection)
    }

    fn record(&mut self, collection: &str, id: u64) -> Result<Option<Values>> {
        self.step()?;
        self.snapshot.content_record(collection, id)
    }

    fn ids(&mut self, collection: &str, field: &str, value: &Value<'_>) -> Result<Vec<u64>> {
        self.step()?;
        self.snapshot.content_ids(collection, field, value)
    }

    fn all(&mut self, collection: &str) -> Result<Vec<u64>> {
        self.look()?;
        self.snapshot.all_content_ids(collection)
    }

    fn file(&mut self, file: &File) -> Result<Vec<u8>> {
        self.look()?;
        self.snapshot.content(file)
    }

    fn look(&self) -> Result<()> {
        self.options.look()
    }
}

/// For a program that reads its own database, such as the check. It has no limit for the time.
impl Source for &Snapshot {
    // Each read of a snapshot looks at the right itself.
    fn check_read(&self, collection: &str) -> Result<()> {
        self.catalog().collection(collection)?;
        Ok(())
    }

    fn record(&mut self, collection: &str, id: u64) -> Result<Option<Values>> {
        self.content_record(collection, id)
    }

    fn ids(&mut self, collection: &str, field: &str, value: &Value<'_>) -> Result<Vec<u64>> {
        self.content_ids(collection, field, value)
    }

    fn all(&mut self, collection: &str) -> Result<Vec<u64>> {
        self.all_content_ids(collection)
    }

    fn file(&mut self, file: &File) -> Result<Vec<u8>> {
        self.content(file)
    }

    fn look(&self) -> Result<()> {
        Ok(())
    }
}

pub(crate) fn text_of(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

pub(crate) fn number_of(value: &Value<'_>) -> Option<u64> {
    match value {
        Value::Int(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

pub(crate) fn json_of(value: &Value<'_>) -> Option<Json> {
    match value {
        Value::Json(text) => serde_json::from_str(text).ok(),
        _ => None,
    }
}

/// A type with its place in the database.
#[derive(Clone, Debug)]
pub(crate) struct StoredType {
    pub id: u64,
    pub sha256: String,
    pub block: Arc<BlockType>,
}

/// Reads types, each of them one time. It is for one request, so no type can change under it, except by
/// [`Types::forget`].
#[derive(Debug, Default)]
pub(crate) struct Types(HashMap<u64, StoredType>);

impl Types {
    pub(crate) fn forget(&mut self, id: u64) {
        self.0.remove(&id);
    }

    pub(crate) fn get(&mut self, from: &mut impl Source, id: u64) -> Result<StoredType> {
        if let Some(known) = self.0.get(&id) {
            return Ok(known.clone());
        }
        let values = from.record(TYPES, id)?.ok_or_else(|| damaged("a type is missing"))?;
        let [name, sha256, definition] = values.as_slice() else {
            return Err(damaged("the fields of a type").into());
        };
        let parts = (text_of(name), text_of(sha256), json_of(definition));
        let (Some(name), Some(sha256), Some(definition)) = parts else {
            return Err(damaged("a type has no definition").into());
        };
        let block = Arc::new(BlockType::new(&name, &definition)?);
        let stored = StoredType { id, sha256, block };
        self.0.insert(id, stored.clone());
        Ok(stored)
    }

    pub(crate) fn named(&mut self, from: &mut impl Source, name: &str) -> Result<StoredType> {
        match self.find(from, name)? {
            Some(found) => Ok(found),
            None => {
                let error = format!("there is no type '{}'", cut(name));
                let hint = "read the types, or make it with set_type";
                Err(InputError::new(error).code(ErrorCode::UnknownName).hint(hint).into())
            }
        }
    }

    pub(crate) fn find(
        &mut self,
        from: &mut impl Source,
        name: &str,
    ) -> Result<Option<StoredType>> {
        let ids = from.ids(TYPES, "name", &Value::Str(name.into()))?;
        ids.first().map(|id| self.get(from, *id)).transpose()
    }
}

/// A block of a draft.
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub id: u64,
    pub document: u64,
    pub parent: Option<u64>,
    pub slot: Option<String>,
    pub rank: i64,
    pub kind: u64,
    pub revision: u64,
    pub settings: Map<String, Json>,
}

pub(crate) mod field {
    //! The positions of the fields of a block.
    pub const PARENT: usize = 1;
    pub const SLOT: usize = 2;
    pub const RANK: usize = 3;
    pub const REVISION: usize = 5;
    pub const SETTINGS: usize = 6;
    pub const TEXT: usize = 7;
}

impl Block {
    pub(crate) fn read(id: u64, values: &Values) -> Result<Self> {
        let wrong = || damaged(&format!("block {id}"));
        let [document, parent, slot, rank, kind, revision, settings, _] = values.as_slice() else {
            return Err(wrong().into());
        };
        let Some(Json::Object(settings)) = json_of(settings) else { return Err(wrong().into()) };
        let Value::Int(rank) = rank else { return Err(wrong().into()) };
        Ok(Self {
            id,
            document: number_of(document).ok_or_else(wrong)?,
            parent: number_of(parent),
            slot: text_of(slot),
            rank: *rank,
            kind: number_of(kind).ok_or_else(wrong)?,
            revision: number_of(revision).ok_or_else(wrong)?,
            settings,
        })
    }

    pub(crate) fn get(from: &mut impl Source, id: u64) -> Result<Self> {
        let hint = "read the outline of the document again";
        let values = from.record(BLOCKS, id)?;
        Self::read(
            id,
            &values.ok_or_else(|| missing(format!("there is no block {id}")).hint(hint))?,
        )
    }

    /// The blocks in this one, in all slots: first by the slot, then by their place.
    pub(crate) fn children(&self, from: &mut impl Source) -> Result<Vec<Self>> {
        let ids = from.ids(BLOCKS, "parent", &Value::Int(self.id.cast_signed()))?;
        let mut children = Vec::with_capacity(ids.len());
        for id in ids {
            children.push(Self::get(from, id)?);
        }
        children.sort_by(|a, b| (&a.slot, a.rank, a.id).cmp(&(&b.slot, b.rank, b.id)));
        Ok(children)
    }

    /// The blocks around this one, the nearest first.
    pub(crate) fn path(&self, from: &mut impl Source) -> Result<Vec<Self>> {
        let mut path: Vec<Self> = Vec::new();
        let mut next = self.parent;
        while let Some(id) = next {
            if path.len() == MAX_LEVELS {
                return Err(damaged("the blocks have too many levels").into());
            }
            let parent = Self::get(from, id)?;
            next = parent.parent;
            path.push(parent);
        }
        Ok(path)
    }
}

/// A draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub id: u64,
    /// `None` after a delete.
    pub path: Option<String>,
    pub revision: u64,
    /// The memory for the values of all its blocks, see [`crate::cost`]. Each change of a block changes
    /// it too, so the limit does not need a look at the other blocks.
    pub size: usize,
}

impl Draft {
    pub(crate) fn get(from: &mut impl Source, id: u64) -> Result<Self> {
        let draft = Self::find(from, id)?.filter(|draft| draft.path.is_some());
        Ok(draft.ok_or_else(|| {
            missing(format!("there is no document {id}")).hint("read the list of the documents")
        })?)
    }

    /// The same, also for a deleted one.
    pub(crate) fn find(from: &mut impl Source, id: u64) -> Result<Option<Self>> {
        let Some(values) = from.record(DOCUMENTS, id)? else { return Ok(None) };
        let revision = values.get(1).and_then(number_of);
        let revision = revision.ok_or_else(|| damaged(&format!("document {id}")))?;
        let size = values.get(2).and_then(number_of).and_then(|size| usize::try_from(size).ok());
        let size = size.ok_or_else(|| damaged(&format!("document {id}")))?;
        Ok(Some(Self { id, path: values.first().and_then(text_of), revision, size }))
    }

    pub(crate) fn at(from: &mut impl Source, path: &str) -> Result<Option<Self>> {
        let ids = from.ids(DOCUMENTS, "path", &Value::Str(path.into()))?;
        Ok(ids.first().map(|id| Self::find(from, *id)).transpose()?.flatten())
    }

    /// All blocks: each parent before its children, and the children in their order.
    pub(crate) fn blocks(&self, from: &mut impl Source) -> Result<Vec<Block>> {
        let ids = from.ids(BLOCKS, "document", &Value::Int(self.id.cast_signed()))?;
        let mut blocks = Vec::with_capacity(ids.len());
        for id in ids {
            blocks.push(Block::get(from, id)?);
        }
        Ok(in_order(self.id, blocks)?)
    }

    /// The first block of the document.
    pub(crate) fn first(&self, from: &mut impl Source) -> Result<Block> {
        // It is the oldest one, except after a restore. So this reads one block mostly.
        for id in from.ids(BLOCKS, "document", &Value::Int(self.id.cast_signed()))? {
            let block = Block::get(from, id)?;
            if block.parent.is_none() {
                return Ok(block);
            }
        }
        Err(damaged(&format!("document {} has no blocks", self.id)).into())
    }
}

/// The blocks of a document as a tree: each parent before its children, and the children in their
/// order.
pub(crate) fn in_order(
    document: u64,
    blocks: Vec<Block>,
) -> std::result::Result<Vec<Block>, InputError> {
    let count = blocks.len();
    let mut children: HashMap<Option<u64>, Vec<Block>> = HashMap::new();
    for block in blocks {
        children.entry(block.parent).or_default().push(block);
    }
    for list in children.values_mut() {
        // The largest first, because the stack below gives back the last one.
        list.sort_by(|a, b| (&b.slot, b.rank, b.id).cmp(&(&a.slot, a.rank, a.id)));
    }
    let mut stack = children.remove(&None).unwrap_or_default();
    if stack.len() != 1 {
        return Err(damaged(&format!("document {document} needs one first block")));
    }
    let mut blocks = Vec::with_capacity(count);
    while let Some(block) = stack.pop() {
        stack.extend(children.remove(&Some(block.id)).unwrap_or_default());
        blocks.push(block);
    }
    if blocks.len() != count {
        return Err(damaged(&format!("a block of document {document} is not in its tree")));
    }
    Ok(blocks)
}
