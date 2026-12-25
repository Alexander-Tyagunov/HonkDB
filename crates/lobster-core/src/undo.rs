//! Takes back changes of the history, and removes the states that are too old or must go away.

use std::ops::Range;

use lobster_store::Direction;

use crate::database::{SCHEMA_TREE, damaged_schema};
use crate::error::{ErrorCode, InputError};
use crate::history::{
    CHANGES_TREE, HISTORY_SLOT, History, LOG_KEY, Log, PURGED, State, all_of, decode_number,
    is_run, no_change, no_history, parts, read_info, two,
};
use crate::time::MICROS_PER_DAY;
use crate::{Result, Writer, keys};

/// One commit removes at most this many old states, so a commit stays fast.
const MAX_EXPIRED: usize = 1000;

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
            while self.remove_states(c, &all, 10_000)? > 0 {}
        }
        loop {
            let changes = self.txn.tree(CHANGES_TREE)?;
            let mut range = changes.range(&[], None, Direction::Forward)?;
            let Some(entry) = range.next_entry()? else { break };
            let number = decode_number(entry.key())?;
            self.txn.delete(CHANGES_TREE, &number.to_be_bytes())?;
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
    /// change, so another undo can take it back too. Returns the records.
    ///
    /// It is an error when a later change touched one of the records.
    pub fn undo(&mut self, number: u64) -> Result<Vec<(String, u64)>> {
        self.refuse_role("take back a change")?;
        if self.catalog.history.is_none() {
            return Err(no_history().into());
        }
        let log = self.log()?;
        let line = self.txn.tree(CHANGES_TREE)?.get(&number.to_be_bytes())?;
        let info = match line.filter(|_| number >= log.first) {
            Some(line) => read_info(number, &line)?,
            None => return Err(no_change(number, &log).into()),
        };
        if info.records == 0 {
            return Err(InputError::new(format!("change {number} changed only the schema"))
                .hint("an undo takes back changes of records")
                .into());
        }
        let mut found = Vec::new();
        for c in 0..self.catalog.collections.len() {
            self.write_index(c, HISTORY_SLOT)?;
            let collection = &self.catalog.collections[c];
            let index = self.txn.tree(&collection.index_tree(HISTORY_SLOT))?;
            let states = self.txn.tree(&collection.history_tree())?;
            let keys = all_of(number);
            let mut range = states.range(&keys.start, Some(&keys.end), Direction::Forward)?;
            while let Some(entry) = range.next_entry()? {
                let (_, first) = parts(entry.key())?;
                let (count, before) = collection.entry(&entry.value()?)?;
                found
                    .extend((first..first.saturating_add(count)).map(|id| (c, id, before.clone())));
            }
            for (_, id, _) in found.iter().filter(|(of, ..)| *of == c) {
                let (id, name) = (*id, &collection.name);
                let end = all_of(id).end;
                let mut later =
                    index.range(&two(id, number + 1), Some(&end), Direction::Reverse)?;
                if let Some(later) = later.next_entry()? {
                    let (_, later) = parts(later.key())?;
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
        // The change has the writes of its triggers too, so they must not run again.
        let were_off = std::mem::replace(&mut self.change.triggers.are_off, true);
        for (c, id, before) in &found {
            let name = self.catalog.collections[*c].name.clone();
            let exists = self.exists(*c, *id)?;
            match before {
                State::Absent if exists => self.delete(&name, *id)?,
                State::Absent => {}
                State::Record(fields) if exists => {
                    let values: Vec<_> =
                        fields.iter().enumerate().map(|(f, (_, v))| (f, v.borrow())).collect();
                    self.update(&name, *id, &values)?;
                }
                State::Record(fields) => {
                    let values: Vec<_> = fields.iter().map(|(_, value)| value.borrow()).collect();
                    self.insert(&name, Some(*id), &values)?;
                }
                State::Purged => {
                    let error = format!("the earlier state of {name} {id} was removed for ever");
                    return Err(InputError::new(error).into());
                }
            }
        }
        self.change.triggers.are_off = were_off;
        self.change.undoes = Some(number);
        let name = |c: usize| self.catalog.collections[c].name.clone();
        Ok(found.into_iter().map(|(c, id, _)| (name(c), id)).collect())
    }

    /// Deletes a record for ever, with all its states in the history, and its id in the saved
    /// answers. The log lines stay.
    pub fn purge(&mut self, collection: &str, id: u64) -> Result<()> {
        self.refuse_role("remove a record for ever")?;
        let c = self.catalog.position(collection)?;
        let exists = self.exists(c, id)?;
        if exists {
            // A trigger could copy the record that must go away.
            let were_off = std::mem::replace(&mut self.change.triggers.are_off, true);
            self.delete(collection, id)?;
            self.change.triggers.are_off = were_off;
        }
        self.write_index(c, HISTORY_SLOT)?;
        let tree = self.catalog.collections[c].history_tree();
        let mut numbers = Vec::new();
        let index = self.txn.tree(&self.catalog.collections[c].index_tree(HISTORY_SLOT))?;
        let of_record = all_of(id);
        let mut range = index.range(&of_record.start, Some(&of_record.end), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            numbers.push(parts(entry.key())?.1);
        }
        if !exists && numbers.is_empty() {
            return Err(InputError::new(format!("{collection} has no record {id}"))
                .code(ErrorCode::RecordNotFound)
                .into());
        }
        for number in numbers {
            let key = two(number, id);
            if let Some(state) = self.txn.tree(&tree)?.get(&key)? {
                let files = self.catalog.collections[c].files_in(&state)?;
                self.remove_files(&files);
            }
            self.txn.put(&tree, &key, &[PURGED])?;
        }
        // The end of the change removes the id from the saved answers.
        self.change.purged.insert((self.catalog.collections[c].number, id));
        Ok(())
    }

    /// Looks for a record without reading it, because it can be large.
    pub(crate) fn exists(&self, c: usize, id: u64) -> Result<bool> {
        let tree = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        Ok(tree.value_len(&keys::record(id))?.is_some())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::{Database, Field, Timestamp, Type, Value};

    #[test]
    fn old_changes_go_away_a_part_at_a_time() {
        let dir = std::env::temp_dir().join(format!("lobster-expire-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::create(dir.join("a.lobster")).unwrap();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
