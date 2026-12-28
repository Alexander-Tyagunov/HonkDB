//! What a note is about: one record, a collection, or the complete database. And who can get it.
//!
//! A note about a record follows this record. When a client cannot read the record, or the record is
//! gone, the note does not exist for the client. An undo that gives the record back also gives the note
//! back. All answers use [`is_open`], so there is only one rule.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use honk_store::{Bytes, Direction};

use super::copy::Copy;
use super::head::Head;
use super::note::Place;
use super::{WRITER, can_see, rank};
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::query::Deadline;
use crate::writer::{id_from_text, no_record};
use crate::{Catalog, Collection, Result, Snapshot, Timestamp, Value, Writer, keys};

/// The most records of one [`Snapshot::count_notes`].
const MAX_COUNTED: usize = 1_000;

/// A record of the database. Its text is such as `orders/17`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RecordRef {
    /// The name of the collection.
    pub collection: String,
    /// The id of the record.
    pub id: u64,
}

impl fmt::Display for RecordRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.collection, self.id)
    }
}

impl FromStr for RecordRef {
    type Err = InputError;

    fn from_str(text: &str) -> std::result::Result<Self, InputError> {
        let parts = text.trim().rsplit_once('/');
        let record = parts.and_then(|(collection, id)| {
            Some(Self { collection: collection.to_owned(), id: id_from_text(id)? })
        });
        record.ok_or_else(|| {
            InputError::new(format!("'{}' is not a record", cut(text)))
                .code(ErrorCode::InvalidValue)
                .hint("write the collection and the id, such as orders/17")
        })
    }
}

/// A record as a note keeps it: the number of its collection, because a name can change, and its id.
pub(super) type Kept = (u32, u64);

/// The records as one text, such as `3/17 4/2`.
pub(super) fn to_text(records: &[Kept]) -> Option<String> {
    let texts: Vec<String> = records.iter().map(|(of, id)| format!("{of}/{id}")).collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}

/// Reads what [`to_text`] made.
pub(super) fn from_text(text: Option<&str>) -> Result<Vec<Kept>> {
    let records = text.into_iter().flat_map(|text| text.split(' '));
    let read = |text: &str| {
        let (of, id) = text.split_once('/')?;
        Some((of.parse().ok()?, id.parse().ok()?))
    };
    records.map(|text| read(text).ok_or_else(damaged_schema)).collect()
}

/// Reads the record that a note is about. It must be in the collection of the note.
pub(super) fn record_from_text(text: Option<&str>, about: Option<u32>) -> Result<Option<u64>> {
    match from_text(text)?[..] {
        [] => Ok(None),
        [(of, id)] if about == Some(of) => Ok(Some(id)),
        _ => Err(damaged_schema()),
    }
}

/// Returns `true` when a client can know about a note. The caller looked at the rule of the role for
/// the memory before.
///
/// `role` is the role of the client in the database, and `catalog` has only the collections that it can
/// see. With `now`, a note that is over is closed. `has_record` tells if the client can read a record.
pub(super) fn is_open(
    head: &Head<'_>,
    role: Option<&str>,
    catalog: &Catalog,
    now: Option<Timestamp>,
    has_record: impl FnOnce(&Collection, u64) -> Result<bool>,
) -> Result<bool> {
    if now.is_some_and(|now| head.until.is_some_and(|until| until <= now))
        || role.is_some_and(|role| !can_see(role, head.role))
    {
        return Ok(false);
    }
    let Some(number) = head.about else { return Ok(true) };
    let Some(about) = catalog.numbered(number) else { return Ok(false) };
    head.record.map_or(Ok(true), |id| has_record(about, id))
}

/// Reads notes with the rights of a client. It remembers which records the client can read, because many
/// notes can be about the same one.
pub(super) struct Reading<'a> {
    view: &'a Snapshot,
    memory: &'a Collection,
    now: Timestamp,
    pub(super) end: Deadline,
    records: RefCell<HashMap<Kept, bool>>,
    /// For the collections of which the client can read all records: the missing ones of the copy.
    gone: Vec<(u32, Arc<HashSet<u64>>)>,
}

impl<'a> Reading<'a> {
    pub(super) fn new(view: &'a Snapshot, memory: &'a Collection, end: Deadline) -> Self {
        let records = RefCell::default();
        Self { view, memory, now: Timestamp::now(), end, records, gone: Vec::new() }
    }

    /// Learns from the copy which records are gone, so that it need not look for each one. After this,
    /// it can read only the notes of the copy.
    pub(super) fn use_copy(&mut self, copy: &Copy) -> Result<()> {
        for of in copy.collections() {
            if let Some(of) = self.view.catalog().numbered(of)
                && self.view.limits.as_ref().is_none_or(|limits| limits.shows_all(of))
            {
                self.gone.push((of.number, copy.gone(self.view, of)?));
            }
        }
        Ok(())
    }

    /// Returns `true` when the client can read this record.
    fn has_record(&self, of: &Collection, id: u64) -> Result<bool> {
        if let Some(known) = self.records.borrow().get(&(of.number, id)) {
            return Ok(*known);
        }
        let has = match &self.view.limits {
            Some(limits) if !limits.shows_all(of) => {
                self.view.stored_until(of, id, self.end)?.is_some()
            }
            // This does not read a long record.
            _ => self.view.records(of)?.value_len(&keys::record(id))?.is_some(),
        };
        self.records.borrow_mut().insert((of.number, id), has);
        Ok(has)
    }

    /// Returns `true` when the client can get this note. The rule of its role for the memory permits it
    /// already.
    pub(super) fn is_open(&self, head: &Head<'_>) -> Result<bool> {
        let role = self.view.limits.as_ref().map(|limits| limits.role.as_str());
        let has_record =
            |of: &Collection, id| match self.gone.iter().find(|(number, _)| *number == of.number) {
                Some((_, gone)) => Ok(!gone.contains(&id)),
                None => self.has_record(of, id),
            };
        is_open(head, role, self.view.catalog(), Some(self.now), has_record)
    }

    /// Returns `true` when the note is from a client with the same rights or more. The others only have
    /// a number for this client.
    pub(super) fn is_trusted(&self, head: &Head<'_>) -> bool {
        self.view.limits.is_some() || rank(head.role) >= rank(WRITER)
    }

    /// A note, when the client can get it.
    pub(super) fn note(&self, id: u64) -> Result<Option<Bytes>> {
        let Some(bytes) = self.view.stored_until(self.memory, id, self.end)? else {
            return Ok(None);
        };
        Ok(self.is_open(&Head::read(&bytes)?)?.then_some(bytes))
    }

    /// A record, when the client can read it.
    pub(super) fn record(&self, of: &Collection, id: u64) -> Result<Option<Bytes>> {
        self.view.stored_until(of, id, self.end)
    }

    /// A collection, when the client can see it.
    pub(super) fn collection(&self, name: &str) -> Option<&Collection> {
        self.view.catalog().collection(name).ok()
    }

    /// The ids of all notes about a record, or about none, also the ones that the client cannot get.
    pub(super) fn ids_about(&self, record: Option<Kept>) -> Result<Vec<u64>> {
        self.end.look()?;
        let tree = self.view.tree(&self.memory.index_tree(Place::Record as usize))?;
        let (start, end) = range_of(record);
        let mut range = tree.range(&start, Some(&end), Direction::Forward)?;
        let mut ids = Vec::new();
        while let Some(entry) = range.next_entry()? {
            if ids.len().is_multiple_of(1_024) {
                self.end.look()?;
            }
            ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
        }
        Ok(ids)
    }

    /// The records of a note that the client can read, with the names of today.
    pub(super) fn names_of(&self, records: &[Kept]) -> Result<Vec<RecordRef>> {
        let mut names = Vec::new();
        for (number, id) in records {
            let Some(of) = self.view.catalog().numbered(*number) else { continue };
            if self.has_record(of, *id)? {
                names.push(RecordRef { collection: of.name.clone(), id: *id });
            }
        }
        Ok(names)
    }
}

/// The keys of the notes about a record in the index, or of the notes about none.
pub(super) fn range_of(record: Option<Kept>) -> (Vec<u8>, Vec<u8>) {
    let text = record.and_then(|record| to_text(&[record]));
    let value = text.map_or(Value::Null, |text| Value::Str(text.into()));
    (keys::index(&value, 0), keys::index(&value, u64::MAX))
}

impl Snapshot {
    /// Counts the notes about each of these records, without the ones that only cite it. A record that
    /// the client cannot read has 0. Without `from_others`, the notes of clients with a role of the
    /// database do not count for a client without one.
    pub fn count_notes(
        &self,
        collection: &str,
        ids: &[u64],
        from_others: bool,
        timeout: Option<Duration>,
    ) -> Result<Vec<u32>> {
        if ids.len() > MAX_COUNTED {
            let error = format!("notes can be counted for at most {MAX_COUNTED} records at a time");
            return Err(InputError::new(error).code(ErrorCode::InvalidValue).into());
        }
        let number = self.catalog().collection(collection)?.number;
        let Some(memory) = self.memory() else { return Ok(vec![0; ids.len()]) };
        let reading = Reading::new(self, memory, Deadline::within(timeout));
        let count = |id: &u64| {
            let mut count = 0;
            for note in reading.ids_about(Some((number, *id)))? {
                reading.end.look()?;
                if let Some(bytes) = reading.note(note)?
                    && (from_others || reading.is_trusted(&Head::read(&bytes)?))
                {
                    count += 1;
                }
            }
            Ok(count)
        };
        ids.iter().map(count).collect()
    }
}

impl Writer<'_> {
    /// Returns `true` when a client with this role can know about a note of the memory `c`.
    pub(super) fn can_get(
        &self,
        c: usize,
        id: u64,
        bytes: &[u8],
        role: &str,
        now: Option<Timestamp>,
    ) -> Result<bool> {
        if self.is_hidden(c, id)? {
            return Ok(false);
        }
        let role = self.change.limits.is_some().then_some(role);
        let has_record = |of: &Collection, id| self.has_record(&of.name, id);
        is_open(&Head::read(bytes)?, role, self.catalog(), now, has_record)
    }

    fn has_record(&self, collection: &str, id: u64) -> Result<bool> {
        let c = self.catalog.position(collection)?;
        Ok(self.exists(c, id)? && !self.is_added(c, id) && !self.is_hidden(c, id)?)
    }

    /// Finds a record for a note. One that the client cannot read is the same as a missing one.
    pub(super) fn record_for_note(&self, collection: &str, id: u64) -> Result<Kept> {
        let of = self.catalog().collection(collection)?;
        if of.memory {
            let error = InputError::new("a note cannot cite the memory itself");
            return Err(error.hint("use links with the ids of the notes").into());
        }
        if !self.has_record(collection, id)? {
            return Err(no_record(collection, id).into());
        }
        Ok((of.number, id))
    }

    /// The ids of the notes about a record.
    pub(crate) fn notes_about(&mut self, c: usize, id: u64) -> Result<Vec<u64>> {
        let Some(m) = self.catalog.collections.iter().position(|of| of.memory) else {
            return Ok(Vec::new());
        };
        let place = Place::Record as usize;
        let (start, end) = range_of(Some((self.catalog.collections[c].number, id)));
        self.ids_in_index(m, place, &start, &end)
    }

    /// The ids of an index of the memory `c` between two keys. An earlier change of this transaction can
    /// have added some.
    pub(super) fn ids_in_index(
        &mut self,
        c: usize,
        place: usize,
        start: &[u8],
        end: &[u8],
    ) -> Result<Vec<u64>> {
        self.write_index(c, place)?;
        let tree = self.txn.tree(&self.catalog.collections[c].index_tree(place))?;
        let mut range = tree.range(start, Some(end), Direction::Forward)?;
        let mut ids = Vec::new();
        while let Some(entry) = range.next_entry()? {
            self.change.work.tick()?;
            ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
        }
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_records_is_read_back() {
        for records in [vec![], vec![(3, 17)], vec![(0, 0), (u32::MAX, u64::MAX)]] {
            assert_eq!(from_text(to_text(&records).as_deref()).unwrap(), records);
        }
        for bad in ["", "3", "3/", "/3", "3/1  4/2", "3/-1", "x/1"] {
            assert!(from_text(Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(record_from_text(Some("3/17"), Some(3)).unwrap(), Some(17));
        for (text, about) in [("3/17", Some(4)), ("3/17", None), ("3/17 3/18", Some(3))] {
            assert!(record_from_text(Some(text), about).is_err(), "{text}");
        }
        assert_eq!("orders/17".parse::<RecordRef>().unwrap().to_string(), "orders/17");
        for bad in ["orders", "orders/", "17", "orders/x", "orders/-1"] {
            assert!(bad.parse::<RecordRef>().is_err(), "{bad}");
        }
    }
}
