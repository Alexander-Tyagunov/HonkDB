//! Collections that only one part of the program can write, because their records have rules together.
//!
//! The content of a website is such a case: its blocks are a tree, and a normal update could make a
//! circle of them. This module only keeps all other writes away. The rules are in `honk-content`.
//!
//! Each write of a record goes through [`Writer::check_content`], also the ones of a query, a trigger, a
//! plan, an import and an undo. So a new kind of write is refused too, without a line for it.

use honk_store::{Direction, Feature};
use serde::{Deserialize, Serialize};

use crate::database::{View, damaged_schema};
use crate::error::{ErrorCode, InputError};
use crate::file::read_content;
use crate::{Collection, Field, File, Result, Snapshot, Value, Writer, keys};

/// What nobody can change in a collection of the content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// The fields and the rules. The records are normal ones.
    Schema,
    /// Also the records: only [`Writer::write_content`] can write them.
    Records,
}

/// The collection with the files of each block, see [`Writer::change_content_uses`].
pub const CONTENT_USES: &str = "content_uses";
/// The collection with the blocks.
pub const CONTENT_BLOCKS: &str = "content_blocks";

/// The values of a record, in the order of the fields.
pub type Values = Vec<Value<'static>>;

fn is_content(collection: &Collection) -> InputError {
    InputError::new(format!("{} is a part of the website content", collection.name))
        .code(ErrorCode::NotAllowed)
}

impl Writer<'_> {
    /// Makes a collection of the content. Only the owner can do it, because an earlier version of HonkDB
    /// cannot open the file after that.
    pub fn create_content(
        &mut self,
        name: &str,
        fields: Vec<Field>,
        protection: Protection,
    ) -> Result<()> {
        self.check_content_owner()?;
        self.create_collection(name, fields)?;
        self.txn.use_feature(Feature::Content)?;
        if let Some(collection) = self.catalog.collections.last_mut() {
            collection.content = Some(protection);
        }
        self.change_schema();
        Ok(())
    }

    /// Fails for each client that is not the owner of the database: only the owner can make or upgrade the
    /// website content.
    pub fn check_content_owner(&self) -> Result<()> {
        self.refuse_role("make the website content")?;
        if self.is_owner() {
            return Ok(());
        }
        let error = InputError::new("only the owner can make the website content");
        let hint = "use honk content create, or a token with the role admin";
        Err(error.code(ErrorCode::OwnerOnly).hint(hint).into())
    }

    /// Runs writes to a collection of the content. A client with a role needs the right to read and to
    /// write all its records: the rules of the content are about records together, and a part of them
    /// that the client cannot see would break them or tell about them.
    pub fn write_content<T>(
        &mut self,
        collection: &str,
        write: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let c = self.catalog.position(collection)?;
        if self.catalog.collections[c].content.is_none() {
            return Err(InputError::new(format!("{collection} is no website content")).into());
        }
        self.check_content_right(collection, true)?;
        self.write_as_engine(c, write)
    }

    /// Changes the list of the files that a block uses: removes records of it, and adds one for each new
    /// file. The list only repeats what the block says, so the right to write all blocks is enough. This
    /// function can write nothing else.
    pub fn change_content_uses(&mut self, block: u64, gone: &[u64], new: &[u64]) -> Result<()> {
        let c = self.catalog.position(CONTENT_USES)?;
        if self.catalog.collections[c].content != Some(Protection::Records) {
            return Err(InputError::new(format!("{CONTENT_USES} is no website content")).into());
        }
        self.check_content_right(CONTENT_BLOCKS, true)?;
        self.write_as_engine(c, |w| {
            gone.iter().try_for_each(|id| w.delete(CONTENT_USES, *id))?;
            new.iter().try_for_each(|file| {
                let values = [Value::Int(block.cast_signed()), Value::Int(file.cast_signed())];
                w.insert(CONTENT_USES, None, &values).map(drop)
            })
        })
    }

    fn write_as_engine<T>(
        &mut self,
        c: usize,
        write: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        // The right is there, so the engine writes and not the client. Otherwise the client could not
        // change a block that it added a moment ago.
        let limits = self.change.limits.take();
        let before = self.change.content.replace(c);
        let result = write(self);
        self.change.content = before;
        self.change.limits = limits;
        result
    }

    /// Fails when a client with a role cannot read all records of a collection, or not write all of them.
    pub fn check_content_right(&self, collection: &str, writes: bool) -> Result<()> {
        let Some(limits) = &self.change.limits else { return Ok(()) };
        // A collection that the client cannot see has the error of an unknown name.
        let target = limits.catalog.collection(collection)?;
        let can = limits.shows_all(target) && (!writes || limits.writes_all(target));
        if can {
            return Ok(());
        }
        let what = if writes { "write" } else { "read" };
        let error = format!("the role '{}' cannot {what} all of {collection}", limits.role);
        let hint = "the website content needs a role without where for its collections";
        Err(InputError::new(error).code(ErrorCode::NotAllowed).hint(hint).into())
    }

    /// Returns `true` when the content has this collection, also when the client cannot see it. An earlier
    /// version of HonkDB can have made the content without it.
    pub fn content_has(&self, collection: &str) -> bool {
        let of = self.catalog.collection(collection);
        of.is_ok_and(|of| of.content.is_some())
    }

    /// Refuses a normal write to the content, also the one of an undo: an old place of a block can be
    /// inside a block that is gone.
    pub(crate) fn check_content(&self, c: usize) -> Result<()> {
        let collection = &self.catalog.collections[c];
        if collection.content != Some(Protection::Records) || self.change.content == Some(c) {
            return Ok(());
        }
        let hint = "use its own operations, such as set_block. To take back a change, use restore";
        Err(is_content(collection).hint(hint).into())
    }

    /// Refuses a change of the fields and the rules of the content, and links to it.
    pub(crate) fn check_content_schema(&self) -> Result<()> {
        let without_old_names = |of: &Collection| Collection { retired: None, ..of.clone() };
        for before in self.checked_schema.collections.iter().filter(|of| of.content.is_some()) {
            let now = self.catalog.numbered(before.number).map(without_old_names);
            if now.as_ref() != Some(&without_old_names(before)) {
                let hint = "its fields and rules cannot change";
                return Err(is_content(before).hint(hint).into());
            }
        }
        Ok(self.catalog.check_content()?)
    }

    /// The values of a record with the changes of this transaction. It does not look at the rights of a
    /// client, see [`Writer::check_content_right`].
    pub fn content_record(&self, collection: &str, id: u64) -> Result<Option<Values>> {
        let c = self.catalog.position(collection)?;
        // The size of the record is counted below. Many reads must stop at a limit too.
        self.change.work.step(0)?;
        if self.exists(c, id)? { self.load(c, id).map(Some) } else { Ok(None) }
    }

    /// The ids of all records. It does not look at the rights of a client.
    pub fn all_content_ids(&self, collection: &str) -> Result<Vec<u64>> {
        let ids = all_ids(self, self.catalog.collection(collection)?)?;
        self.change.work.step(ids.len() * size_of::<u64>())?;
        Ok(ids)
    }

    /// The bytes of a file in a record of this transaction.
    pub fn content_file(&self, file: &File) -> Result<Vec<u8>> {
        if let Some(content) = file.new_content() {
            return Ok(content.to_vec());
        }
        let found = read_content(self, &file.sha256(), file.size())?;
        self.change.work.step(found.as_ref().map_or(0, |found| found.len()))?;
        Ok(found.ok_or_else(damaged_schema)?.to_vec())
    }

    /// The ids of the records with this value in a field with an index, in their order. It does not look
    /// at the rights of a client.
    pub fn content_ids(
        &mut self,
        collection: &str,
        field: &str,
        value: &Value<'_>,
    ) -> Result<Vec<u64>> {
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        self.write_index(c, f)?;
        let ids = ids_with(&*self, &self.catalog.collections[c], f, value)?;
        self.change.work.step(ids.len() * size_of::<u64>())?;
        Ok(ids)
    }
}

impl Snapshot {
    /// The values of a record.
    pub fn content_record(&self, collection: &str, id: u64) -> Result<Option<Values>> {
        let collection = self.readable(collection)?;
        let Some(bytes) = self.stored(collection, id)? else { return Ok(None) };
        let mut reader = crate::record::Reader::new(&bytes, 0);
        let fields = collection.fields.iter();
        let values = fields
            .map(|field| Ok(crate::Choices::decode(reader.value()?, &field.ty)?.into_owned()));
        values.collect::<Result<_>>().map(Some)
    }

    /// The ids of the records with this value in a field with an index, in their order.
    pub fn content_ids(
        &self,
        collection: &str,
        field: &str,
        value: &Value<'_>,
    ) -> Result<Vec<u64>> {
        let collection = self.readable(collection)?;
        ids_with(self, collection, collection.field(field)?, value)
    }

    /// The ids of all records.
    pub fn all_content_ids(&self, collection: &str) -> Result<Vec<u64>> {
        all_ids(self, self.readable(collection)?)
    }

    /// Finds a collection whose records the client can all read.
    fn readable(&self, name: &str) -> Result<&Collection> {
        let collection = self.catalog().collection(name)?;
        if !self.sees_all(collection) {
            let hint = "the website content needs a role without where for its collections";
            let error = InputError::new(format!("this client cannot read all of {name}"));
            return Err(error.code(ErrorCode::NotAllowed).hint(hint).into());
        }
        Ok(collection)
    }
}

fn all_ids(view: &impl View, collection: &Collection) -> Result<Vec<u64>> {
    let tree = view.tree(&collection.records_tree())?;
    let mut range = tree.range(&[], None, Direction::Forward)?;
    let mut ids = Vec::new();
    while let Some(entry) = range.next_entry()? {
        ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
    }
    Ok(ids)
}

fn ids_with(
    view: &impl View,
    collection: &Collection,
    f: usize,
    value: &Value<'_>,
) -> Result<Vec<u64>> {
    if !collection.fields[f].indexed {
        let error = format!("'{}' of {} has no index", collection.fields[f].name, collection.name);
        return Err(InputError::new(error).into());
    }
    let tree = view.tree(&collection.index_tree(f))?;
    let (start, end) = (keys::index(value, 0), keys::index(value, u64::MAX));
    let mut range = tree.range(&start, Some(&end), Direction::Forward)?;
    let mut ids = Vec::new();
    while let Some(entry) = range.next_entry()? {
        ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
    }
    Ok(ids)
}

impl crate::Catalog {
    /// Returns `true` when the database has the content of a website.
    pub fn has_content(&self) -> bool {
        self.collections.iter().any(|collection| collection.content.is_some())
    }

    /// Checks that no rule can change the content, and that no other collection needs it.
    pub(crate) fn check_content(&self) -> std::result::Result<(), InputError> {
        for collection in self.collections.iter().filter(|of| of.content.is_some()) {
            let has_rules = !(collection.checks.is_empty()
                && collection.computed.is_empty()
                && collection.together.is_empty()
                && collection.triggers.is_empty());
            if has_rules {
                return Err(is_content(collection).hint("it cannot have rules"));
            }
            // A delete in the content must not fail because of another collection.
            let links = self.links_to(&collection.name);
            let other = links.iter().find(|(c, _)| self.collections[*c].content.is_none());
            if let Some((c, f)) = other {
                let source = &self.collections[*c];
                let hint = format!("{}.{} cannot link to it", source.name, source.fields[*f].name);
                return Err(is_content(collection).hint(hint));
            }
        }
        Ok(())
    }
}
