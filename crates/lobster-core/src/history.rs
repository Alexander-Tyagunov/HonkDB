//! The history: who changed which records, when and why, and how each record was before.
//!
//! A change is all that one caller does in one transaction. Its log line is in the tree `changes`.
//! For each record that it touched, the tree `history/<collection>` has the state before it. The
//! state after it is the state before the next change of the record, or the record of today.

use std::ops::Range;
use std::path::Path;

use lobster_store::{Direction, Feature};
use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;
use crate::database::{SCHEMA_TREE, damaged_schema, decode_u64};
use crate::dry_run::FullRecord;
use crate::error::InputError;
use crate::record::{self, Reader};
use crate::{Collection, Database, Result, Snapshot, Timestamp, Type, Value, Writer};

pub(crate) const CHANGES_TREE: &str = "changes";
pub(crate) const LOG_KEY: &[u8] = b"history";

/// The number of the index that finds the changes of a record. It is above those of all fields and
/// groups. A key is the id of the record and then the number of the change.
pub(crate) const HISTORY_SLOT: usize = 2000;

/// How long a new database of the programs keeps its history.
const DEFAULT_DAYS: u32 = 90;

/// The first byte of a state.
const ABSENT: u8 = 0;
const RECORD: u8 = 1;
pub(crate) const PURGED: u8 = 2;

/// The most characters of a name or a reason in the log.
const MAX_LOG_TEXT: usize = 500;

/// The setting of a database that keeps its history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    /// Older changes go away by and by. `None` keeps all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

/// One line of the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeInfo {
    /// The numbers of the changes increase and have no gaps.
    #[serde(skip)]
    pub number: u64,
    /// Never earlier than the change before, also when the clock of the computer goes back.
    #[serde(with = "micros")]
    pub at: Timestamp,
    /// The name of the token or of the program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Why, in the words of the person or the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The change that this one took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<u64>,
    /// How many records it touched.
    pub records: u64,
    /// It changed collections, fields or rules.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub schema: bool,
}

/// A record before or after a change.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The record did not exist.
    Absent,
    /// The stored fields. A computed field is not in the history.
    Record(FullRecord),
    /// Somebody removed this state for ever.
    Purged,
}

/// What a change did to one record.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordChange {
    /// The log line of the change.
    pub change: ChangeInfo,
    /// The name of the collection.
    pub collection: String,
    /// The id of the record.
    pub id: u64,
    /// The state before the change.
    pub before: State,
    /// The state after the change.
    pub after: State,
}

/// The numbers of the changes that the file has.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Log {
    /// The first change with all its states.
    pub(crate) first: u64,
    pub(crate) last: u64,
    #[serde(with = "micros")]
    pub(crate) last_at: Timestamp,
}

/// The change that the transaction makes now.
#[derive(Debug, Default)]
pub(crate) struct OpenChange {
    by: Option<String>,
    reason: Option<String>,
    pub(crate) undoes: Option<u64>,
    schema: bool,
    records: u64,
    pub(crate) log: Option<Log>,
}

/// A time in the file is a number.
mod micros {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::Timestamp;

    #[allow(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
    pub(super) fn serialize<S: Serializer>(at: &Timestamp, to: S) -> Result<S::Ok, S::Error> {
        at.micros().serialize(to)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Timestamp, D::Error> {
        Timestamp::from_micros(i64::deserialize(from)?).ok_or_else(|| D::Error::custom("no time"))
    }
}

impl Collection {
    pub(crate) fn history_tree(&self) -> String {
        format!("history/{}", self.number)
    }

    /// Reads a state with the names and the types of today.
    pub(crate) fn state(&self, bytes: &[u8]) -> Result<State> {
        match bytes.split_first() {
            Some((&ABSENT, [])) => Ok(State::Absent),
            Some((&PURGED, [])) => Ok(State::Purged),
            Some((&RECORD, bytes)) => {
                let mut reader = Reader::new(bytes, 0);
                let mut fields = Vec::with_capacity(self.fields.len());
                for field in &self.fields {
                    let value = match (reader.value()?, &field.ty) {
                        // The text of an earlier list stays a text.
                        (Value::Str(name), Type::Choice(choices)) => {
                            match choices.position(&name) {
                                Some(position) => choices.at(position).into_owned(),
                                None => Value::Str(name.into_owned().into()),
                            }
                        }
                        (value, _) => value.into_owned(),
                    };
                    fields.push((field.name.clone(), value));
                }
                if reader.position() < bytes.len() {
                    return Err(damaged_schema());
                }
                Ok(State::Record(fields))
            }
            _ => Err(damaged_schema()),
        }
    }
}

pub(crate) fn two(first: u64, second: u64) -> Vec<u8> {
    [first.to_be_bytes(), second.to_be_bytes()].concat()
}

/// Both numbers of a key in the history or in its index.
pub(crate) fn parts(key: &[u8]) -> Result<(u64, u64)> {
    let (first, second) = key.split_at_checked(8).ok_or_else(damaged_schema)?;
    let number = |bytes: &[u8]| bytes.try_into().map(u64::from_be_bytes);
    match (number(first), number(second)) {
        (Ok(first), Ok(second)) => Ok((first, second)),
        _ => Err(damaged_schema()),
    }
}

/// All keys that start with `first`.
pub(crate) fn all_of(first: u64) -> Range<Vec<u8>> {
    two(first, 0)..two(first.saturating_add(1), 0)
}

pub(crate) fn no_history() -> InputError {
    InputError::new("this database keeps no history")
        .hint("turn it on with: lobster history DB --keep 90")
}

pub(crate) fn read_info(number: u64, bytes: &[u8]) -> Result<ChangeInfo> {
    let info: ChangeInfo = serde_json::from_slice(bytes).map_err(|_| damaged_schema())?;
    Ok(ChangeInfo { number, ..info })
}

fn read_log(bytes: Option<&[u8]>) -> Result<Log> {
    let Some(bytes) = bytes else {
        return Ok(Log { first: 1, last: 0, last_at: Timestamp::EPOCH });
    };
    let log: Log = serde_json::from_slice(bytes).map_err(|_| damaged_schema())?;
    // An id is below 2^63, and the numbers of the changes follow the same limit.
    if log.first == 0 || log.last >= i64::MAX as u64 || log.first > log.last + 1 {
        return Err(damaged_schema());
    }
    Ok(log)
}

fn short(text: &str) -> Option<String> {
    let clean = |c: char| if c.is_control() { ' ' } else { c };
    let text: String = text.trim().chars().take(MAX_LOG_TEXT).map(clean).collect();
    (!text.is_empty()).then_some(text)
}

impl Writer<'_> {
    /// Keeps the history from now on, or changes how long. `None` stops it and removes all of it.
    pub fn set_history(&mut self, history: Option<History>) -> Result<()> {
        if let Some(History { days: Some(0) }) = history {
            return Err(InputError::new("a history needs at least 1 day").into());
        }
        if self.catalog.history == history {
            return Ok(());
        }
        if history.is_some() {
            self.txn.use_feature(Feature::History)?;
        } else {
            self.remove_history()?;
        }
        self.catalog.history = history;
        self.change_schema();
        Ok(())
    }

    /// Writes into the log who makes this change, and why. It is for the changes until the end of
    /// the transaction, or of the function in [`Database::change`].
    pub fn sign(&mut self, by: &str, reason: Option<&str>) {
        self.change.by = short(by);
        self.change.reason = reason.and_then(short);
    }

    /// The number of this change in the history, or `None` when it did nothing until now.
    pub fn change_number(&mut self) -> Result<Option<u64>> {
        let is_in_log = self.change.schema || self.change.records > 0;
        if self.catalog.history.is_none() || !is_in_log {
            return Ok(None);
        }
        Ok(Some(self.log()?.last + 1))
    }

    /// Notes a change of the schema in the log.
    pub(crate) fn note_schema(&mut self) {
        self.change.schema = true;
    }

    pub(crate) fn log(&mut self) -> Result<Log> {
        if let Some(log) = self.change.log {
            return Ok(log);
        }
        let log = read_log(self.txn.tree(SCHEMA_TREE)?.get(LOG_KEY)?.as_deref())?;
        self.change.log = Some(log);
        Ok(log)
    }

    /// Keeps the state of a record before its first change in this change. `is_new` is a promise
    /// that the history does not have this record yet.
    pub(crate) fn keep(
        &mut self,
        c: usize,
        id: u64,
        before: Option<&[Value<'_>]>,
        is_new: bool,
    ) -> Result<()> {
        if self.catalog.history.is_none() {
            return Ok(());
        }
        let number = self.log()?.last + 1;
        let tree = self.catalog.collections[c].history_tree();
        let key = two(number, id);
        if !is_new && self.txn.tree(&tree)?.get(&key)?.is_some() {
            return Ok(());
        }
        let mut state = vec![ABSENT];
        if let Some(values) = before {
            state[0] = RECORD;
            record::encode_plain(values, &mut state);
        }
        self.txn.put(&tree, &key, &state)?;
        self.change.records += 1;
        self.change_index(c, HISTORY_SLOT, two(id, number), true)
    }

    /// Writes the log line of the change. The next call of a function starts a new change.
    pub(crate) fn finish_change(&mut self) -> Result<()> {
        let change = std::mem::take(&mut self.change);
        if self.catalog.history.is_none() || !(change.schema || change.records > 0) {
            return Ok(());
        }
        let mut log = match change.log {
            Some(log) => log,
            None => read_log(self.txn.tree(SCHEMA_TREE)?.get(LOG_KEY)?.as_deref())?,
        };
        log.last += 1;
        log.last_at = log.last_at.max(Timestamp::now());
        let info = ChangeInfo {
            number: log.last,
            at: log.last_at,
            by: change.by,
            reason: change.reason,
            undoes: change.undoes,
            records: change.records,
            schema: change.schema,
        };
        let line = serde_json::to_vec(&info).map_err(|_| damaged_schema())?;
        self.txn.put(CHANGES_TREE, &log.last.to_be_bytes(), &line)?;
        self.expire(&mut log)?;
        let log = serde_json::to_vec(&log).map_err(|_| damaged_schema())?;
        self.txn.put(SCHEMA_TREE, LOG_KEY, &log)?;
        Ok(())
    }
}

pub(crate) fn no_change(number: u64, log: &Log) -> InputError {
    let error = InputError::new(format!("the history has no change {number}"));
    if log.first > log.last {
        return error.hint("the history is empty");
    }
    error.hint(format!("it has the changes {} to {}", log.first, log.last))
}

pub(crate) fn decode_number(key: &[u8]) -> Result<u64> {
    key.try_into().map(u64::from_be_bytes).map_err(|_| damaged_schema())
}

impl Snapshot {
    fn log(&self) -> Result<Log> {
        if self.catalog().history.is_none() {
            return Err(no_history().into());
        }
        read_log(self.tree(SCHEMA_TREE)?.get(LOG_KEY)?.as_deref())
    }

    /// The last changes, the newest first. `before` gives only changes with a lower number.
    pub fn changes(&self, before: Option<u64>, limit: usize) -> Result<Vec<ChangeInfo>> {
        let log = self.log()?;
        let end = before.unwrap_or(u64::MAX).to_be_bytes();
        let tree = self.tree(CHANGES_TREE)?;
        let mut range = tree.range(&log.first.to_be_bytes(), Some(&end), Direction::Reverse)?;
        let mut changes = Vec::new();
        while changes.len() < limit
            && let Some(entry) = range.next_entry()?
        {
            changes.push(read_info(decode_number(entry.key())?, &entry.value()?)?);
        }
        Ok(changes)
    }

    /// The log line of one change.
    pub fn change(&self, number: u64) -> Result<ChangeInfo> {
        let log = self.log()?;
        let line = self.tree(CHANGES_TREE)?.get(&number.to_be_bytes())?;
        match line.filter(|_| number >= log.first) {
            Some(line) => read_info(number, &line),
            None => Err(no_change(number, &log).into()),
        }
    }

    /// The records of one change, with their states before and after it.
    pub fn changed_records(&self, number: u64, limit: usize) -> Result<Vec<RecordChange>> {
        let change = self.change(number)?;
        let mut found = Vec::new();
        for collection in &self.catalog().collections {
            let tree = self.tree(&collection.history_tree())?;
            let keys = all_of(number);
            let mut range = tree.range(&keys.start, Some(&keys.end), Direction::Forward)?;
            while found.len() < limit
                && let Some(entry) = range.next_entry()?
            {
                let (_, id) = parts(entry.key())?;
                let before = collection.state(&entry.value()?)?;
                found.push(RecordChange {
                    change: change.clone(),
                    collection: collection.name.clone(),
                    id,
                    before,
                    after: self.state_after(collection, id, number)?,
                });
            }
        }
        Ok(found)
    }

    /// The changes of one record, the newest first.
    pub fn record_history(
        &self,
        collection: &str,
        id: u64,
        limit: usize,
    ) -> Result<Vec<RecordChange>> {
        let log = self.log()?;
        let collection = self.catalog().collection(collection)?;
        let index = self.tree(&collection.index_tree(HISTORY_SLOT))?;
        let states = self.tree(&collection.history_tree())?;
        let mut range =
            index.range(&two(id, log.first), Some(&all_of(id).end), Direction::Reverse)?;
        let mut found: Vec<RecordChange> = Vec::new();
        while found.len() < limit
            && let Some(entry) = range.next_entry()?
        {
            let (_, number) = parts(entry.key())?;
            let state = states.get(&two(number, id))?.ok_or_else(damaged_schema)?;
            let after = match found.last() {
                Some(later) => later.before.clone(),
                None => self.state_now(collection, id)?,
            };
            found.push(RecordChange {
                change: self.change(number)?,
                collection: collection.name.clone(),
                id,
                before: collection.state(&state)?,
                after,
            });
        }
        Ok(found)
    }

    fn state_after(&self, collection: &Collection, id: u64, number: u64) -> Result<State> {
        let index = self.tree(&collection.index_tree(HISTORY_SLOT))?;
        let mut range =
            index.range(&two(id, number + 1), Some(&all_of(id).end), Direction::Forward)?;
        let Some(next) = range.next_entry()? else {
            return self.state_now(collection, id);
        };
        let (_, number) = parts(next.key())?;
        let states = self.tree(&collection.history_tree())?;
        collection.state(&states.get(&two(number, id))?.ok_or_else(damaged_schema)?)
    }

    fn state_now(&self, collection: &Collection, id: u64) -> Result<State> {
        let Some(mut record) = self.full_record(&collection.name, id)? else {
            return Ok(State::Absent);
        };
        record.truncate(collection.fields.len());
        Ok(State::Record(record))
    }
}

/// Checks the log and all states. Without a history, there must be none.
pub(crate) fn check_history(snapshot: &Snapshot) -> Result<()> {
    let catalog: &Catalog = snapshot.catalog();
    let changes = snapshot.tree(CHANGES_TREE)?;
    let log = read_log(snapshot.tree(SCHEMA_TREE)?.get(LOG_KEY)?.as_deref())?;
    let mut range = changes.range(&[], None, Direction::Forward)?;
    let (mut last, mut last_at) = (None, Timestamp::EPOCH);
    while let Some(entry) = range.next_entry()? {
        let info = read_info(decode_number(entry.key())?, &entry.value()?)?;
        if last.is_some_and(|last| info.number != last + 1) || info.at < last_at {
            return Err(damaged_schema());
        }
        (last, last_at) = (Some(info.number), info.at);
    }
    // Only the first change can be a part of one, while it goes away.
    let is_right = match last {
        Some(last) => {
            last == log.last
                && [1, 2].contains(&(changes.len() + log.first).saturating_sub(log.last))
        }
        None => log.first == log.last + 1,
    };
    if !is_right || (catalog.history.is_none() && last.is_some()) {
        return Err(damaged_schema());
    }
    let first = (log.last + 1).saturating_sub(changes.len());
    for collection in &catalog.collections {
        let states = snapshot.tree(&collection.history_tree())?;
        let index = snapshot.tree(&collection.index_tree(HISTORY_SLOT))?;
        if states.len() != index.len() {
            return Err(damaged_schema());
        }
        let next = snapshot.tree(SCHEMA_TREE)?.get(collection.next_id_key().as_bytes())?;
        let next = next.map_or(Ok(1), |bytes| decode_u64(&bytes))?;
        let mut range = states.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let (number, id) = parts(entry.key())?;
            collection.state(&entry.value()?)?;
            let is_known = (first..=log.last).contains(&number) && (1..next).contains(&id);
            if !is_known || index.get(&two(id, number))?.is_none() {
                return Err(damaged_schema());
            }
        }
    }
    Ok(())
}

impl Database {
    /// Makes a new database that keeps its history for 90 days, see [`Database::create`].
    pub fn create_with_history(path: impl AsRef<Path>) -> Result<Self> {
        let db = Self::create(path)?;
        db.change(|writer| writer.set_history(Some(History { days: Some(DEFAULT_DAYS) })))?;
        Ok(db)
    }
}
