//! Reads the history for a person or an agent, and checks it.

use honk_store::Direction;

use crate::database::{SCHEMA_TREE, View, damaged_schema, decode_u64};
use crate::error::InputError;
use crate::history::{
    CHANGES_TREE, ChangeInfo, HISTORY_SLOT, LOG_KEY, Log, RUN, RecordChange, State, all_of,
    decode_number, find_run, is_run, no_change, no_history, parts, read_info, read_log, read_run,
    two,
};
use crate::record::Reader;
use crate::{Catalog, Choices, Collection, Field, Result, Snapshot, Timestamp};

impl Catalog {
    /// Takes the notes and the names of the memory out of the line of a change. Returns `false` when
    /// nothing else is in it.
    pub(crate) fn hide_notes(
        &self,
        memory: &Collection,
        view: &impl View,
        change: &mut ChangeInfo,
    ) -> Result<bool> {
        let (tree, keys) = (view.tree(&memory.history_tree())?, all_of(change.number));
        let mut range = tree.range(&keys.start, Some(&keys.end), Direction::Forward)?;
        let mut notes = 0_u64;
        while let Some(entry) = range.next_entry()? {
            notes = notes.saturating_add(memory.entry(&entry.value()?)?.0);
        }
        change.records = change.records.saturating_sub(notes);
        // A line is `renamed A to B`, or `renamed A.x to A.y` for a field.
        let is_of_memory = |word: &str| {
            let name = word.split_once('.').map_or(word, |(name, _)| name);
            self.is_of_memory(memory, name)
        };
        let before = change.renamed.len();
        change.renamed.retain(|line| !line.split(' ').skip(1).step_by(2).any(is_of_memory));
        let had_more = notes > 0 || before > change.renamed.len();
        Ok(change.records > 0 || change.schema || !had_more)
    }
}

impl Snapshot {
    fn log(&self) -> Result<Log> {
        self.refuse_role()?;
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
            let change = read_info(decode_number(entry.key())?, &entry.value()?)?;
            changes.extend(self.shown(change)?);
        }
        Ok(changes)
    }

    /// The log line of one change.
    pub fn change(&self, number: u64) -> Result<ChangeInfo> {
        let change = self.line(number)?;
        match self.shown(change)? {
            Some(change) => Ok(change),
            None => Err(no_change(number, &self.log()?).into()),
        }
    }

    /// Takes the hidden notes out of the line of a change. A change of only such notes is not there.
    fn shown(&self, mut change: ChangeInfo) -> Result<Option<ChangeInfo>> {
        let Some(memory) = &self.hidden else { return Ok(Some(change)) };
        let is_there = self.catalog().hide_notes(memory, self, &mut change)?;
        Ok(is_there.then_some(change))
    }

    /// The line as it is in the file.
    fn line(&self, number: u64) -> Result<ChangeInfo> {
        let log = self.log()?;
        let line = self.tree(CHANGES_TREE)?.get(&number.to_be_bytes())?;
        match line.filter(|_| number >= log.first) {
            Some(line) => read_info(number, &line),
            None => Err(no_change(number, &log).into()),
        }
    }

    /// The number of the last change. `None` without a history, and for a client with a role.
    pub fn last_change(&self) -> Result<Option<u64>> {
        if self.limits.is_some() || self.catalog().history.is_none() {
            return Ok(None);
        }
        Ok(Some(self.log()?.last))
    }

    /// Checks that the file can show the records after this change.
    pub(crate) fn known_change(&self, number: u64) -> Result<u64> {
        let log = self.log()?;
        if number == log.last || (log.first..=log.last).contains(&number) {
            return Ok(number);
        }
        Err(no_change(number, &log).into())
    }

    /// The last change that is not later than `at`.
    pub(crate) fn change_at(&self, at: Timestamp) -> Result<u64> {
        let log = self.log()?;
        if at >= log.last_at {
            return Ok(log.last);
        }
        // Without a change, the history begins at the last one that it lost.
        let begin = if log.first > log.last { log.last_at } else { self.line(log.first)?.at };
        if at < begin {
            return Err(InputError::new(format!("the history begins at {begin}"))
                .hint("use that time or a later one")
                .into());
        }
        // The numbers have no gaps, and the times never go back.
        let (mut found, mut after) = (log.first, log.last + 1);
        while after - found > 1 {
            let middle = found + (after - found) / 2;
            if self.line(middle)?.at <= at { found = middle } else { after = middle }
        }
        Ok(found)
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
                let (_, first) = parts(entry.key())?;
                let (count, before) = collection.entry(&entry.value()?)?;
                for id in first..first.saturating_add(count.min((limit - found.len()) as u64)) {
                    found.push(RecordChange {
                        change: change.clone(),
                        collection: collection.name.clone(),
                        id,
                        before: before.clone(),
                        after: self.state_after(collection, id, number)?,
                    });
                }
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
            let before = collection.state(&state)?;
            self.add_line(&mut found, collection, id, number, before)?;
        }
        let run = find_run(&self.tree(&collection.created_tree())?, id)?;
        if let Some(run) = run.filter(|run| run.number >= log.first && found.len() < limit) {
            self.add_line(&mut found, collection, id, run.number, State::Absent)?;
        }
        Ok(found)
    }

    /// Adds an earlier change of a record.
    fn add_line(
        &self,
        found: &mut Vec<RecordChange>,
        collection: &Collection,
        id: u64,
        number: u64,
        before: State,
    ) -> Result<()> {
        let after = match found.last() {
            Some(later) => later.before.clone(),
            None => self.state_now(collection, id)?,
        };
        let (change, collection) = (self.change(number)?, collection.name.clone());
        found.push(RecordChange { change, collection, id, before, after });
        Ok(())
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
        let Some(bytes) = self.stored(collection, id)? else { return Ok(State::Absent) };
        let mut reader = Reader::new(&bytes, 0);
        let mut one = |field: &Field| {
            let value = Choices::decode(reader.value()?, &field.ty)?.into_owned();
            Ok((field.name.clone(), value))
        };
        Ok(State::Record(collection.fields.iter().map(&mut one).collect::<Result<_>>()?))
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
        let created = snapshot.tree(&collection.created_tree())?;
        if states.len() != index.len() + created.len() {
            return Err(damaged_schema());
        }
        let mut end = 0;
        let mut range = created.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let run = read_run(entry.key(), &entry.value()?)?;
            let state = states.get(&two(run.number, run.first))?;
            let is_run =
                state.is_some_and(|s| s[..] == [&[RUN][..], &run.count.to_be_bytes()].concat());
            if run.first < end || !is_run {
                return Err(damaged_schema());
            }
            end = run.first + run.count;
        }
        let next = snapshot.tree(SCHEMA_TREE)?.get(collection.next_id_key().as_bytes())?;
        let next = next.map_or(Ok(1), |bytes| decode_u64(&bytes))?;
        let mut range = states.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let (number, id) = parts(entry.key())?;
            let bytes = entry.value()?;
            let (count, _) = collection.entry(&bytes)?;
            let last = id.checked_add(count).ok_or_else(damaged_schema)?;
            let is_known = (first..=log.last).contains(&number) && id > 0 && last <= next;
            // The loop above found each run that the other tree has.
            if !is_known || (!is_run(&bytes) && index.get(&two(id, number))?.is_none()) {
                return Err(damaged_schema());
            }
        }
    }
    Ok(())
}
