//! Takes back changes of the history, and removes the states that are too old or must go away.

use std::ops::Range;

use honk_store::Direction;

use crate::database::{SCHEMA_TREE, damaged_schema};
use crate::error::{ErrorCode, InputError};
use crate::history::{
    CHANGES_TREE, HISTORY_SLOT, History, LOG_KEY, Log, PURGED, State, all_of, decode_number,
    is_run, no_change, no_history, parts, read_info, two,
};
use crate::time::MICROS_PER_DAY;
use crate::{Error, NoteRight, Result, Writer, keys};

/// One commit removes at most this many old states, so a commit stays fast.
const MAX_EXPIRED: usize = 1000;
/// The bytes that a record needs in the list of an undo, and in the ones that a dry run makes from it.
const LIST_COST: usize = 160;
/// The bytes of a number in a list that grows to the double.
const NUMBER_COST: usize = 24;

/// What [`Writer::undo`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undone {
    /// The records that have their earlier state again, each with its collection.
    pub records: Vec<(String, u64)>,
    /// The change also did something to the schema, and this stays: a new field for example.
    pub keeps_schema: bool,
}

impl Writer<'_> {
    /// Removes some of the changes that are too old.
    pub(crate) fn expire(&mut self, log: &mut Log) -> Result<()> {
        let Some(History { days: Some(days) }) = self.catalog.history else { return Ok(()) };
        let limit = log.last_at.micros().saturating_sub(i64::from(days) * MICROS_PER_DAY);
        let mut room = MAX_EXPIRED;
        while room > 0 {
            let changes = self.txn.tree(CHANGES_TREE)?;
            let mut range = changes.range(&[], None, Direction::Forward)?;
            let Some(entry) = range.next_entry()? else { return Ok(()) };
            let number = decode_number(entry.key())?;
            if number >= log.last || read_info(number, &entry.value()?)?.at.micros() >= limit {
                return Ok(());
            }
            // From now on no one can read this change, also when a part of it stays for a while.
            log.first = log.first.max(number + 1);
            for c in 0..self.catalog.collections.len() {
                room -= self.remove_states(c, &all_of(number), room)?;
                if room == 0 {
                    return Ok(());
                }
            }
            self.txn.delete(CHANGES_TREE, &number.to_be_bytes())?;
            room -= 1;
        }
        Ok(())
    }

    /// Removes at most `room` entries of a collection, and returns how many.
    fn remove_states(&mut self, c: usize, range: &Range<Vec<u8>>, room: usize) -> Result<usize> {
        let collection = &self.catalog.collections[c];
        let (tree, created) = (collection.history_tree(), collection.created_tree());
        let mut found = Vec::new();
        let states = self.txn.tree(&tree)?;
        let mut range = states.range(&range.start, Some(&range.end), Direction::Forward)?;
        while found.len() < room
            && let Some(entry) = range.next_entry()?
        {
            let state = entry.value()?;
            self.change.work.step(state.len())?;
            let files = collection.files_in(&state)?;
            found.push((parts(entry.key())?, is_run(&state), files));
        }
        for ((number, id), is_run, files) in &found {
            self.remove_files(files);
            self.txn.delete(&tree, &two(*number, *id))?;
            if *is_run {
                self.txn.delete(&created, &keys::record(*id))?;
            } else {
                self.change_index(c, HISTORY_SLOT, two(*id, *number), false)?;
            }
        }
        Ok(found.len())
    }

    pub(crate) fn remove_history(&mut self) -> Result<()> {
        self.change.runs.clear();
        let all = two(0, 0)..two(u64::MAX, u64::MAX);
        for c in 0..self.catalog.collections.len() {
            while self.remove_states(c, &all, MAX_EXPIRED)? > 0 {
                self.check_memory()?;
            }
        }
        loop {
            let changes = self.txn.tree(CHANGES_TREE)?;
            let mut range = changes.range(&[], None, Direction::Forward)?;
            let Some(entry) = range.next_entry()? else { break };
            self.change.work.step(entry.key().len())?;
            let number = decode_number(entry.key())?;
            self.txn.delete(CHANGES_TREE, &number.to_be_bytes())?;
            self.check_memory()?;
        }
        // The numbers go on, so a number never means two changes.
        let mut log = self.log()?;
        log.first = log.last + 1;
        self.change.log = Some(log);
        let log = serde_json::to_vec(&log).map_err(|_| damaged_schema())?;
        self.txn.put(SCHEMA_TREE, LOG_KEY, &log)?;
        Ok(())
    }

    /// Takes back a change: each record that it touched gets its earlier state. This is a new
    /// change, so another undo can take it back too. The schema stays as it is.
    ///
    /// It is an error when a later change touched one of the records.
    pub fn undo(&mut self, number: u64) -> Result<Undone> {
        self.refuse_role("take back a change")?;
        if self.catalog.history.is_none() {
            return Err(no_history().into());
        }
        let log = self.log()?;
        let line = self.txn.tree(CHANGES_TREE)?.get(&number.to_be_bytes())?;
        let mut info = match line.filter(|_| number >= log.first) {
            Some(line) => read_info(number, &line)?,
            None => return Err(no_change(number, &log).into()),
        };
        // A change of notes only is not there, as in the history of this client.
        if let Some(memory) = self.catalog.secret_memory()
            && !self.catalog.hide_notes(memory, &*self, &mut info)?
        {
            return Err(no_change(number, &log).into());
        }
        if info.records == 0 {
            let hint = match info.renamed.is_empty() {
                true => "an undo takes back changes of records",
                false => "to take back a rename, rename to the old name",
            };
            return Err(InputError::new(format!("change {number} changed only the schema"))
                .hint(hint)
                .into());
        }
        for c in 0..self.catalog.collections.len() {
            if self.catalog.notes < NoteRight::Write
                && self.catalog.collections[c].memory
                && self.next_state(c, number, &two(number, 0))?.is_some()
            {
                // The undo would write notes. Some clients must not learn that the change has some, so the
                // error does not tell the reason.
                return Err(InputError::new(format!(
                    "this client cannot take back change {number}"
                ))
                .code(ErrorCode::NotAllowed)
                .hint("ask the owner of the database")
                .into());
            }
            self.write_index(c, HISTORY_SLOT)?;
            if info.schema {
                self.check_same_fields(c, number)?;
            }
            self.check_not_later(c, number, &log)?;
        }
        // The change has the writes of its triggers too, so they must not run again.
        let were_off = std::mem::replace(&mut self.change.triggers.are_off, true);
        let mut changed = Vec::new();
        for c in 0..self.catalog.collections.len() {
            let name = self.catalog.collections[c].name.clone();
            let mut start = two(number, 0);
            // The states can be large, so only one of them is in the memory.
            while let Some((first, count, before)) = self.next_state(c, number, &start)? {
                for id in first..first.saturating_add(count) {
                    if !changed.is_empty() {
                        self.change.work.step(LIST_COST)?;
                    }
                    // Only for this write, also when it fails. No trigger runs in it.
                    self.change.gives_back = true;
                    let result = self.take_back(c, id, &before);
                    self.change.gives_back = false;
                    result.map_err(|error| schema_is_newer(error, number))?;
                    self.hold(LIST_COST + name.len())?;
                    changed.push((name.clone(), id));
                }
                let Some(next) = first.checked_add(1) else { break };
                start = two(number, next);
            }
        }
        self.change.triggers.are_off = were_off;
        self.change.undoes = Some(number);
        Ok(Undone { records: changed, keeps_schema: info.schema })
    }

    /// Fails for a change that added fields and filled them. An undo cannot remove a field, and the
    /// records would lose their values in it.
    ///
    /// The log does not tell which change added a field. A fill keeps the records as they were before
    /// the fields, so such a state has fewer values than the collection has fields. This refuses also
    /// a change that did something else to the schema and to records, when fields came later.
    fn check_same_fields(&self, c: usize, number: u64) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let states = self.txn.tree(&collection.history_tree())?;
        let keys = all_of(number);
        let mut range = states.range(&keys.start, Some(&keys.end), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let state = entry.value()?;
            self.change.work.step(state.len())?;
            if collection.is_before_fields(&state)? {
                let name = &collection.name;
                let error = format!(
                    "change {number} changed the schema, and {name} has fields that its records did \
                     not have then"
                );
                return Err(InputError::new(error)
                    .hint("an undo cannot remove a field: change the records instead")
                    .into());
            }
        }
        Ok(())
    }

    /// Fails when a change after `number` touched one of the records of this change.
    fn check_not_later(&self, c: usize, number: u64, log: &Log) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let index = self.txn.tree(&collection.index_tree(HISTORY_SLOT))?;
        let states = self.txn.tree(&collection.history_tree())?;
        let keys = all_of(number);
        let mut range = states.range(&keys.start, Some(&keys.end), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let (_, first) = parts(entry.key())?;
            let count = collection.entry(&entry.value()?)?.0;
            for id in first..first.saturating_add(count) {
                self.change.work.tick()?;
                let end = all_of(id).end;
                let mut later =
                    index.range(&two(id, number + 1), Some(&end), Direction::Reverse)?;
                if let Some(later) = later.next_entry()? {
                    let (_, later) = parts(later.key())?;
                    let name = &collection.name;
                    let error = format!("{name} {id} changed again in change {later}");
                    let hint = if later > log.last {
                        "undo the other change in its own request".to_owned()
                    } else {
                        format!("undo change {later} first, or change the record")
                    };
                    return Err(InputError::new(error).hint(hint).into());
                }
            }
        }
        Ok(())
    }

    /// Reads the next entry of a change from the key `start` on: the first id, the number of ids, and
    /// their state.
    fn next_state(&self, c: usize, number: u64, start: &[u8]) -> Result<Option<(u64, u64, State)>> {
        let collection = &self.catalog.collections[c];
        let states = self.txn.tree(&collection.history_tree())?;
        let mut range = states.range(start, Some(&all_of(number).end), Direction::Forward)?;
        let Some(entry) = range.next_entry()? else { return Ok(None) };
        let (_, first) = parts(entry.key())?;
        let bytes = entry.value()?;
        self.change.work.add(bytes.len());
        let (count, before) = collection.entry(&bytes)?;
        Ok(Some((first, count, before)))
    }

    /// Gives a record its earlier state.
    fn take_back(&mut self, c: usize, id: u64, before: &State) -> Result<()> {
        let name = self.catalog.collections[c].name.clone();
        let exists = self.exists(c, id)?;
        match before {
            State::Absent if exists => self.delete(&name, id),
            State::Absent => Ok(()),
            State::Record(fields) if exists => {
                let values: Vec<_> =
                    fields.iter().enumerate().map(|(f, (_, v))| (f, v.borrow())).collect();
                self.update(&name, id, &values)
            }
            State::Record(fields) => {
                let values: Vec<_> = fields.iter().map(|(_, value)| value.borrow()).collect();
                self.insert(&name, Some(id), &values).map(drop)
            }
            State::Purged => {
                let error = format!("the earlier state of {name} {id} was removed for ever");
                Err(InputError::new(error).into())
            }
        }
    }

    /// Deletes a record for ever, with all its states in the history, and its id in the saved
    /// answers. The log lines stay. The notes about the record go away in the same way.
    pub fn purge(&mut self, collection: &str, id: u64) -> Result<()> {
        self.refuse_role("remove a record for ever")?;
        let c = self.catalog.position(collection)?;
        // The owner does not have to forget a note before.
        let was_there = self.purge_one(c, id, self.is_owner())?;
        // Without a history, a deleted record can be gone while its notes are still there.
        let notes = self.notes_about(c, id)?;
        // A client without the right to the notes must not learn that there are some.
        if !was_there && (notes.is_empty() || self.catalog.hides_memory()) {
            return Err(InputError::new(format!("{collection} has no record {id}"))
                .code(ErrorCode::RecordNotFound)
                .into());
        }
        // The engine removes them, and not the client, so its right does not matter.
        let right = std::mem::replace(&mut self.catalog.notes, NoteRight::Write);
        let memory = self.catalog.collections.iter().position(|of| of.memory);
        let result = memory.map_or(Ok(()), |m| {
            notes.into_iter().try_for_each(|note| self.purge_one(m, note, true).map(drop))
        });
        // Also after an error, the client has only its own right.
        self.catalog.notes = right;
        result
    }

    /// The result is `false` when there is no record and no earlier state of it.
    fn purge_one(&mut self, c: usize, id: u64, can_delete_note: bool) -> Result<bool> {
        let collection = &self.catalog.collections[c].name.clone();
        self.is_purge = true;
        let exists = self.exists(c, id)?;
        if exists {
            // A trigger could copy the record that must go away.
            let were_off = std::mem::replace(&mut self.change.triggers.are_off, true);
            let writes_note = std::mem::replace(&mut self.change.writes_note, can_delete_note);
            let deleted = self.delete(collection, id);
            self.change.writes_note = writes_note;
            deleted?;
            self.change.triggers.are_off = were_off;
        }
        self.write_index(c, HISTORY_SLOT)?;
        let tree = self.catalog.collections[c].history_tree();
        let mut numbers = Vec::new();
        let index = self.txn.tree(&self.catalog.collections[c].index_tree(HISTORY_SLOT))?;
        let of_record = all_of(id);
        let mut range = index.range(&of_record.start, Some(&of_record.end), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            self.change.work.tick()?;
            self.hold(NUMBER_COST)?;
            numbers.push(parts(entry.key())?.1);
        }
        let was_there = exists || !numbers.is_empty();
        for number in numbers {
            let key = two(number, id);
            if let Some(state) = self.txn.tree(&tree)?.get(&key)? {
                self.change.work.add(state.len());
                self.change.work.tick()?;
                let files = self.catalog.collections[c].files_in(&state)?;
                self.remove_files(&files);
            }
            self.txn.put(&tree, &key, &[PURGED])?;
            self.check_memory()?;
        }
        // The end of the change removes the id from the saved answers.
        self.change.purged.insert((self.catalog.collections[c].number, id));
        Ok(was_there)
    }

    /// Looks for a record without reading it, because it can be large.
    pub(crate) fn exists(&self, c: usize, id: u64) -> Result<bool> {
        let tree = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        Ok(tree.value_len(&keys::record(id))?.is_some())
    }
}

/// Tells why an earlier state is not valid now. The state followed the rules of its time, so a missing
/// value means that the field, or its rule, is newer.
fn schema_is_newer(error: Error, number: u64) -> Error {
    match error {
        Error::Input(error) if error.code == ErrorCode::Required => error
            .context(format_args!(
                "the schema changed after the earlier records of change {number}"
            ))
            .hint("the earlier record has no value for this field: write the record again with one")
            .into(),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::{Database, Field, Timestamp, Type, Value};

    #[test]
    fn old_changes_go_away_a_part_at_a_time() {
        let dir = std::env::temp_dir().join(format!("honk-expire-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::create(dir.join("a.honk")).unwrap();
        db.change(|w| {
            w.create_collection("a", vec![Field::new("n", Type::Int)])?;
            w.set_history(Some(History { days: Some(30) }))
        })
        .unwrap();
        // The third change is larger than the part that one commit removes.
        db.change(|w| (0..1500).try_for_each(|n| w.insert("a", None, &[Value::Int(n)]).map(drop)))
            .unwrap();
        db.change(|w| (1..=1500).try_for_each(|id| w.update("a", id, &[(0, Value::Null)])))
            .unwrap();
        let update = |days: i64, n: i64| {
            db.change(move |w| {
                let mut log = w.log()?;
                let later = Timestamp::now().micros() + days * MICROS_PER_DAY;
                log.last_at = Timestamp::from_micros(later).unwrap();
                w.change.log = Some(log);
                w.update("a", 1, &[(0, Value::Int(n))])
            })
            .unwrap();
            db.check().unwrap();
        };
        let numbers = || {
            let changes = db.read().unwrap().changes(None, 100).unwrap();
            changes.iter().map(|change| change.number).collect::<Vec<_>>()
        };
        update(29, -1);
        assert_eq!(numbers(), [4, 3, 2, 1]);
        // A part of the third change is still in the file, but no one can use it.
        update(31, -2);
        assert_eq!(numbers(), [5, 4]);
        assert!(db.change(|w| w.undo(3)).unwrap_err().to_string().contains("no change 3"));
        assert_eq!(db.read().unwrap().record_history("a", 1500, 9).unwrap(), []);
        update(31, -3);
        assert_eq!(numbers(), [6, 5, 4]);
        let states = |db: &Database| {
            let snapshot = db.read().unwrap();
            let tree = snapshot.catalog().collection("a").unwrap().history_tree();
            snapshot.tree(&tree).unwrap().len()
        };
        assert_eq!(states(&db), 3);
        // Windows keeps the folder while the file is open.
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
