//! Links in a write: the search for broken ones, and links to records that the caller added in the
//! same change.

use lobster_store::Direction;
use serde_json::{Map, Value as Json};

use crate::error::{ErrorCode, InputError};
use crate::{JsonTexts, Result, Value, Writer, keys};

/// A link that goes to no record. It has ids that a client must perhaps not learn, so it is only for
/// the program that made the change. No message has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenLink {
    /// The collection and the id of the record with the link.
    pub from: (String, u64),
    /// The field with the link.
    pub field: String,
    /// The collection and the id that the link has.
    pub to: (String, u64),
}

impl Writer<'_> {
    /// Checks the links that changed since the last call.
    pub(crate) fn check_links(&mut self) -> Result<()> {
        for (t, id) in std::mem::take(&mut self.link_targets) {
            let target = &self.catalog.collections[t];
            if self.txn.tree(&target.records_tree())?.get(&keys::record(id))?.is_some() {
                continue;
            }
            let name = target.name.clone();
            for (c, f) in self.catalog.links_to(&name) {
                self.write_index(c, f)?;
                if let Some(from_id) = self.find_link(c, f, id)? {
                    let error = self.broken(c, from_id, t, id)?;
                    return Err(error.link(self.broken_link(c, from_id, f, id)).into());
                }
            }
        }
        Ok(())
    }

    fn broken(&self, c: usize, from_id: u64, t: usize, id: u64) -> Result<InputError> {
        let name = &self.catalog.collections[t].name;
        if self.is_hidden(c, from_id)? {
            // A trigger can have deleted the target, so its name can be a secret too.
            let error = "a record that you cannot read links to a deleted record";
            return Ok(InputError::new(error).code(ErrorCode::BrokenLink));
        }
        if self.is_added(t, id) {
            // Only a trigger can make this link, and the client must not learn the id.
            let from = self.name_of(c, from_id);
            let error = format!("{from} links to a new record of {name} that is deleted");
            return Ok(InputError::new(error).code(ErrorCode::BrokenLink));
        }
        Ok(self.missing_link(c, from_id, name, id))
    }

    /// The link in field `f` of the record `from_id`, for the program.
    pub(crate) fn broken_link(&self, c: usize, from_id: u64, f: usize, id: u64) -> BrokenLink {
        let from = &self.catalog.collections[c];
        let to = match &from.fields[f].ty {
            crate::Type::Link(target) => target.clone(),
            _ => String::new(),
        };
        BrokenLink {
            from: (from.name.clone(), from_id),
            field: from.fields[f].name.clone(),
            to: (to, id),
        }
    }

    /// Finds a record whose link field `f` has the value `id`.
    fn find_link(&self, c: usize, f: usize, id: u64) -> Result<Option<u64>> {
        let mut start = Vec::new();
        keys::encode(&Value::Int(id as i64), &mut start);
        let end = keys::successor(start.clone());
        let tree = self.txn.tree(&self.catalog.collections[c].index_tree(f))?;
        let mut range = tree.range(&start, end.as_deref(), Direction::Forward)?;
        Ok(range.next_entry()?.and_then(|entry| keys::id_of(entry.key())))
    }

    /// The same as [`Writer::insert_json`], but the links in the fields `own` can go to records that
    /// the client added in this change.
    ///
    /// A client with a role cannot do that with an id, because it could guess the next one. The
    /// caller must have found the ids in another way than from the client.
    ///
    /// The values in `texts` go into the file as they are, see [`JsonTexts`].
    pub fn insert_with_own(
        &mut self,
        collection: &str,
        object: &Map<String, Json>,
        own: &[String],
        texts: &JsonTexts,
    ) -> Result<u64> {
        self.change.own_links = self.positions(collection, own)?;
        let id = self.insert_texts(collection, object, texts);
        self.change.own_links.clear();
        id
    }

    /// The same as [`Writer::update_json`], with links and texts as in [`Writer::insert_with_own`].
    pub fn update_with_own(
        &mut self,
        collection: &str,
        id: u64,
        object: &Map<String, Json>,
        own: &[String],
        texts: &JsonTexts,
    ) -> Result<()> {
        self.change.own_links = self.positions(collection, own)?;
        let updated = self.update_texts(collection, id, object, texts);
        self.change.own_links.clear();
        updated
    }

    fn positions(&self, collection: &str, fields: &[String]) -> Result<Vec<usize>> {
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        let source = &self.catalog.collections[self.writable(collection)?];
        fields.iter().map(|name| Ok(source.field(name)?)).collect()
    }

    /// Returns `true` when the record is there and the client can read it.
    pub fn can_read(&self, collection: &str, id: u64) -> Result<bool> {
        let c = self.catalog.position(collection)?;
        match self.change.limits {
            Some(_) => Ok(!self.is_hidden(c, id)?),
            None => Ok(self.stored(c, id)?.is_some()),
        }
    }
}
