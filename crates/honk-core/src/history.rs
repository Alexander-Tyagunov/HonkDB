//! The history: who changed which records, when and why, and how each record was before.
//!
//! A change is all that one caller does in one transaction. Its log line is in the tree `changes`.
//! For each record that it touched, the tree `history/<collection>` has the state before it. The
//! state after it is the state before the next change of the record, or the record of today.
//!
//! New records have no state before, and most of them come in a row. A run is one entry for all of
//! them: the first id and the number of ids. The tree `created/<collection>` finds the run of a
//! record. A run has only ids that no record had before, so two runs never have the same id.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use honk_store::{Direction, Feature, Tree};
use serde::{Deserialize, Serialize};

use crate::database::{SCHEMA_TREE, damaged_schema};
use crate::dry_run::FullRecord;
use crate::error::InputError;
use crate::pattern_rules::Held;
use crate::record::{self, Reader};
use crate::roles::{Limits, WrittenLink};
use crate::rule_time::RuleTime;
use crate::triggers::Triggers;
use crate::work::ChangeWork;
use crate::{
    Catalog, Collection, Database, NoteRight, Result, Secret, Timestamp, Type, Value, Writer, keys,
};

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
/// Not a state: the number of new records from this id.
pub(crate) const RUN: u8 = 3;

/// The most characters of a name or a reason in the log.
const MAX_LOG_TEXT: usize = 500;

/// The steps after a purge or after the history is removed, in their order. All programs show this
/// text. A backup from before the upgrade is one of the older copies. A damaged file can be the only
/// place of newer data.
pub const AFTER_PURGE: &str = "Older bytes can remain in the file and in copies. Run honk \
    upgrade, make a new backup and check it with honk check, then delete all older copies, also \
    .before-upgrade. But keep a damaged file, also one that is now .before-restore, while newer \
    data can be only in it.";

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
    /// The renames in their order, for example `renamed customers.phone to customers.mobile`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed: Vec<String>,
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
    /// An undo gives a record a state of the history now, so its values are not new.
    pub(crate) gives_back: bool,
    /// An operation of the memory writes now, so a note is not a normal record.
    pub(crate) writes_note: bool,
    /// The position of the collection that an operation of the website content writes now.
    pub(crate) content: Option<usize>,
    pub(crate) triggers: Triggers,
    pub(crate) rule_time: RuleTime,
    pub(crate) work: ChangeWork,
    /// The role of the client, and the links that it wrote.
    pub(crate) limits: Option<Arc<Limits>>,
    /// The place for the patterns of the role.
    pub(crate) held: Held,
    /// The schema before the change of a client that must not change what a role shows.
    pub(crate) guarded: Option<Box<Catalog>>,
    /// The first part of [`Writer::changed_roles`], until the last call of
    /// [`Writer::check_places_of_roles`].
    pub(crate) changed_roles: BTreeSet<String>,
    /// The same for [`Writer::roles_changed`].
    pub(crate) working_roles: BTreeSet<String>,
    pub(crate) links: Vec<WrittenLink>,
    /// The fields of the record that the client writes now whose links can go to its new records.
    pub(crate) own_links: Vec<usize>,
    /// For a collection: the first id of the records that this change added.
    pub(crate) added_from: BTreeMap<usize, u64>,
    /// The number of the collection and the id of each record that this change purged.
    pub(crate) purged: BTreeSet<(u32, u64)>,
    /// This change added fields to a collection.
    pub(crate) adds_fields: bool,
    /// The collection and the field that each new record must have a value for since this change.
    pub(crate) now_required: BTreeSet<(usize, usize)>,
    pub(crate) schema: bool,
    /// The lines of [`ChangeInfo::renamed`].
    pub(crate) renamed: Vec<String>,
    /// See [`Writer::is_first_old_name`].
    pub(crate) is_first_old_name: bool,
    /// See [`Writer::reuse_names`].
    pub(crate) reused_names: Vec<String>,
    /// The numbers of the collections whose records the client changed, see `answers.rs`.
    pub(crate) touched: BTreeSet<u32>,
    records: u64,
    pub(crate) log: Option<Log>,
    /// For a collection: the first id and the number of ids of the run that still grows.
    pub(crate) runs: BTreeMap<usize, (u64, u64)>,
}

impl OpenChange {
    /// The name of the token or of the program.
    pub(crate) fn author(&self) -> Option<&str> {
        self.by.as_deref()
    }

    /// Why the client writes, in its own words.
    pub(crate) fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
}

/// A time in the file is a number.
pub(crate) mod micros {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::Timestamp;

    #[allow(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
    pub(crate) fn serialize<S: Serializer>(at: &Timestamp, to: S) -> Result<S::Ok, S::Error> {
        at.micros().serialize(to)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Timestamp, D::Error> {
        Timestamp::from_micros(i64::deserialize(from)?).ok_or_else(|| D::Error::custom("no time"))
    }
}

impl Collection {
    pub(crate) fn history_tree(&self) -> String {
        format!("history/{}", self.number)
    }

    pub(crate) fn created_tree(&self) -> String {
        format!("created/{}", self.number)
    }

    /// Reads an entry of the history: its number of records, and their state.
    pub(crate) fn entry(&self, bytes: &[u8]) -> Result<(u64, State)> {
        match bytes.split_first() {
            Some((&RUN, count)) => Ok((decode_number(count)?, State::Absent)),
            _ => Ok((1, self.state(bytes)?)),
        }
    }

    /// Returns `true` when an entry of the history is a record from before the last fields came. A state
    /// has a value for each field of its time.
    pub(crate) fn is_before_fields(&self, entry: &[u8]) -> Result<bool> {
        let Some((&RECORD, values)) = entry.split_first() else { return Ok(false) };
        let Some(others) = self.fields.len().checked_sub(1) else { return Ok(false) };
        Ok(!record::has_more_values(values, others)?)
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

/// New records of one change.
pub(crate) struct Run {
    pub(crate) number: u64,
    pub(crate) first: u64,
    pub(crate) count: u64,
}

pub(crate) fn is_run(state: &[u8]) -> bool {
    state.first() == Some(&RUN)
}

pub(crate) fn read_run(first: &[u8], bytes: &[u8]) -> Result<Run> {
    let (number, count) = parts(bytes)?;
    let first = decode_number(first)?;
    // The end of a run must be a number too.
    match first.checked_add(count) {
        Some(_) if count > 0 => Ok(Run { number, first, count }),
        _ => Err(damaged_schema()),
    }
}

/// Finds the run that has this id.
pub(crate) fn find_run(created: &Tree<'_>, id: u64) -> Result<Option<Run>> {
    let end = id.saturating_add(1).to_be_bytes();
    let mut range = created.range(&[], Some(&end), Direction::Reverse)?;
    let Some(entry) = range.next_entry()? else { return Ok(None) };
    let run = read_run(entry.key(), &entry.value()?)?;
    Ok((id - run.first < run.count).then_some(run))
}

pub(crate) fn no_history() -> InputError {
    InputError::new("this database keeps no history")
        .hint("turn it on with: honk history DB --keep 90")
}

pub(crate) fn read_info(number: u64, bytes: &[u8]) -> Result<ChangeInfo> {
    let info: ChangeInfo = serde_json::from_slice(bytes).map_err(|_| damaged_schema())?;
    Ok(ChangeInfo { number, ..info })
}

pub(crate) fn read_log(bytes: Option<&[u8]>) -> Result<Log> {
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
        // A forgotten note can go away for ever here, so its words must leave the memory too.
        self.is_purge = true;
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

    /// The number of this change in the history, or `None` when it did nothing until now. A client
    /// with a role gets `None`, because the number counts the changes of all clients.
    pub fn change_number(&mut self) -> Result<Option<u64>> {
        let is_in_log = self.change.schema || self.change.records > 0;
        if self.catalog.history.is_none() || self.change.limits.is_some() || !is_in_log {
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
        if self.catalog.collections[c].memory {
            self.changed_notes.insert(id);
        }
        if self.catalog.history.is_none() {
            return Ok(());
        }
        let number = self.log()?.last + 1;
        if is_new {
            self.change.records += 1;
            if let Some((first, count)) = self.change.runs.get_mut(&c)
                && *first + *count == id
            {
                *count += 1;
                return Ok(());
            }
            self.write_run(c)?;
            self.change.runs.insert(c, (id, 1));
            return Ok(());
        }
        let collection = &self.catalog.collections[c];
        let is_in = |(first, count): &(u64, u64)| (*first..first + count).contains(&id);
        if self.change.runs.get(&c).is_some_and(is_in) {
            return Ok(());
        }
        let run = find_run(&self.txn.tree(&collection.created_tree())?, id)?;
        if run.is_some_and(|run| run.number == number) {
            return Ok(());
        }
        let tree = collection.history_tree();
        let key = two(number, id);
        // The state can be large, so this does not read it.
        if self.txn.tree(&tree)?.value_len(&key)?.is_some() {
            return Ok(());
        }
        let mut state = vec![ABSENT];
        if let Some(values) = before {
            state[0] = RECORD;
            record::encode_plain(values, &mut state);
            self.add_files(values)?;
        }
        self.change.work.add(state.len());
        self.txn.put(&tree, &key, &state)?;
        self.change.records += 1;
        self.change_index(c, HISTORY_SLOT, two(id, number), true)
    }

    fn write_run(&mut self, c: usize) -> Result<()> {
        let Some((first, count)) = self.change.runs.remove(&c) else { return Ok(()) };
        let number = self.log()?.last + 1;
        let collection = &self.catalog.collections[c];
        let (states, created) = (collection.history_tree(), collection.created_tree());
        let run = [&[RUN][..], &count.to_be_bytes()].concat();
        self.txn.put(&states, &two(number, first), &run)?;
        self.txn.put(&created, &keys::record(first), &two(number, count))?;
        Ok(())
    }

    /// Writes the log line of the change. The next call of a function starts a new change.
    pub(crate) fn finish_change(&mut self) -> Result<()> {
        if self.change.triggers.has_failed {
            // The caller did not look at the error. The first write is there, and the rest is not.
            let error = "a trigger failed, so this change cannot be saved";
            return Err(InputError::new(error).into());
        }
        if self.change.work.is_partial() {
            let error = "a change stopped before its end, so it cannot be saved";
            return Err(InputError::new(error).into());
        }
        while let Some(c) = self.change.runs.keys().next().copied() {
            self.write_run(c)?;
        }
        let change = std::mem::take(&mut self.change);
        // The next change of this transaction can be of another client.
        self.catalog.notes = NoteRight::Write;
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
            renamed: change.renamed,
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

impl Database {
    /// Makes a new database that keeps its history for 90 days, see [`Database::create`].
    pub fn create_with_history(path: impl AsRef<Path>) -> Result<Self> {
        Self::create_with_history_as(path, None)
    }

    /// The same, but encrypted when there is a secret.
    pub fn create_with_history_as(path: impl AsRef<Path>, secret: Option<&Secret>) -> Result<Self> {
        let db = Self::create_as(path, secret)?;
        db.change(|writer| writer.set_history(Some(History { days: Some(DEFAULT_DAYS) })))?;
        Ok(db)
    }
}
