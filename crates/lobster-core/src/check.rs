//! Checks the records, the indexes and the links of one snapshot.

use lobster_store::{Direction, Error as StoreError, Tree};

use crate::answers::check_answers;
use crate::conditions::broken_check;
use crate::database::{SCHEMA_TREE, Snapshot, decode_u64};
use crate::file::check_files;
use crate::history_read::check_history;
use crate::numbers::{Numbers, check_numbers};
use crate::record::Reader;
use crate::rule_time::RuleTime;
use crate::writer::check_values;
use crate::{Choices, Collection, Result, Timestamp, Type, Value, keys};

/// What an error names when the time for the rules is over.
const COPY: &str = "the copy";

/// What [`crate::Database::check`] read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckReport {
    /// All records.
    pub records: u64,
    /// The entries of all indexes.
    pub index_entries: u64,
    /// Pages with data.
    pub live_pages: u64,
    /// Pages that new data can use.
    pub free_pages: u64,
}

/// `time` counts only the rules and not the reading, because a large database needs long for that.
pub(crate) fn run(
    store: &lobster_store::CheckReport,
    snapshot: &Snapshot,
    time: &RuleTime,
) -> Result<CheckReport> {
    let mut report =
        CheckReport { live_pages: store.live, free_pages: store.free, ..CheckReport::default() };
    for collection in &snapshot.catalog().collections {
        let records = check_collection(snapshot, collection, time)?;
        let indexes = collection.fields.iter().filter(|field| field.indexed).count() as u64;
        for group in &collection.together {
            report.index_entries += snapshot.tree(&collection.index_tree(group.slot()))?.len();
        }
        report.records += records;
        report.index_entries += records * indexes;
    }
    snapshot.schedules(Timestamp::now())?;
    check_history(snapshot)?;
    check_files(snapshot)?;
    check_answers(snapshot)?;
    Ok(report)
}

fn check_collection(snapshot: &Snapshot, collection: &Collection, time: &RuleTime) -> Result<u64> {
    let name = &collection.name;
    let next_id = snapshot.tree(SCHEMA_TREE)?.get(collection.next_id_key().as_bytes())?;
    let next_id = next_id.map_or(Ok(1), |bytes| decode_u64(&bytes))?;
    let records = snapshot.records(collection)?;

    let mut indexes = Vec::new();
    for (f, field) in collection.fields.iter().enumerate().filter(|(_, field)| field.indexed) {
        let tree = snapshot.tree(&collection.index_tree(f))?;
        // Each record has its entry, which the loop below checks. With the same number of
        // entries, the index has no other ones.
        if tree.len() != records.len() {
            return Err(damaged(format!("the index of {name}.{} has a wrong size", field.name)));
        }
        let target = match &field.ty {
            Type::Link(target) => Some(snapshot.records(snapshot.catalog().collection(target)?)?),
            _ => None,
        };
        if field.unique {
            check_unique(&tree, name, &field.name)?;
        }
        indexes.push((f, tree, target));
    }

    // For each unique group: its index, and the number of records that must be in it.
    let mut groups = Vec::new();
    for group in &collection.together {
        let tree = snapshot.tree(&collection.index_tree(group.slot()))?;
        check_unique(&tree, name, &group.fields.join("', '"))?;
        groups.push((group, tree, 0));
    }

    let conditions = time.run(COPY, |_| Ok(snapshot.catalog().conditions(collection)?))?;
    let mut numbers = Numbers::new();
    let mut range = records.range(&[], None, Direction::Forward)?;
    while let Some(entry) = range.next_entry()? {
        let id = keys::id_of(entry.key()).filter(|id| entry.key().len() == 8 && *id > 0);
        let id = id.ok_or_else(|| damaged(format!("{name} has a record without a valid id")))?;
        if id >= next_id {
            return Err(damaged(format!("{name} {id} is above the next free id {next_id}")));
        }
        let bytes = entry.value()?;
        let mut reader = Reader::new(&bytes, 0);
        let values: Result<Vec<Value<'_>>> =
            collection.fields.iter().map(|f| Choices::decode(reader.value()?, &f.ty)).collect();
        let wrong = |why: String| damaged(format!("{name} {id}: {why}"));
        let values = values.map_err(|error| wrong(error.to_string()))?;
        check_values(collection, &values).map_err(|error| wrong(error.to_string()))?;
        if !check_numbers(snapshot, collection, &values, &mut numbers)? {
            return Err(wrong("its number is above the last one".into()));
        }
        let broken =
            time.run(COPY, |end| broken_check(collection, &conditions, id, &values, end))?;
        if let Some(check) = broken {
            return Err(wrong(format!("it breaks the check '{}'", check.condition)));
        }
        if reader.position() != bytes.len() {
            return Err(wrong("it has more values than fields".into()));
        }
        for (group, index, count) in &mut groups {
            let Some(key) = group.key(collection, &values, id)? else { continue };
            if index.get(&key)?.is_none() {
                return Err(wrong(format!("the index of {group} does not have it")));
            }
            *count += 1;
        }
        for (f, index, target) in &indexes {
            let field = &collection.fields[*f].name;
            if index.get(&keys::index(&values[*f], id))?.is_none() {
                return Err(wrong(format!("the index of '{field}' does not have it")));
            }
            if let (Some(target), Value::Int(to)) = (target, &values[*f])
                && target.get(&keys::record(*to as u64))?.is_none()
            {
                return Err(wrong(format!("'{field}' links to {to}, which does not exist")));
            }
        }
    }
    for (group, index, count) in &groups {
        if index.len() != *count {
            return Err(damaged(format!("the index of {group} of {name} has a wrong size")));
        }
    }
    Ok(records.len())
}

/// The entries of an index are in order, so two equal values are neighbours.
fn check_unique(index: &Tree<'_>, collection: &str, field: &str) -> Result<()> {
    let mut last = Vec::new();
    let mut range = index.range(&keys::after_nulls(), None, Direction::Forward)?;
    while let Some(entry) = range.next_entry()? {
        let value = entry.key().split_last_chunk::<8>().map(|(value, _)| value);
        if value == Some(&last[..]) {
            return Err(damaged(format!("two records of {collection} have the same '{field}'")));
        }
        last.clear();
        last.extend_from_slice(value.unwrap_or_default());
    }
    Ok(())
}

fn damaged(what: String) -> crate::Error {
    StoreError::Corrupt(what).into()
}
