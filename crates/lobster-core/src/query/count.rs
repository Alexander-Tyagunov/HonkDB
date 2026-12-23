//! Work that needs only the number of keys in a tree, and not the records.

use lobster_store::Direction;

use super::bind::{Bound, Stage};
use super::exec::{Operator, Output, Values, push};
use super::expr::Links;
use super::plan::{Access, Count, tree_name};
use crate::database::{Snapshot, damaged_schema};
use crate::record::Reader;
use crate::{Choices, Collection, Result, Value, keys};

/// The number of keys to read in a group before the tree gives the number of the others. To ask the
/// tree costs about as much as to read this many keys.
const READ_FIRST: u64 = 64;

struct Group {
    /// The key without the id.
    value: Vec<u8>,
    /// The first id.
    id: u64,
    rows: u64,
}

/// Makes the rows of an `agg count()` from the keys of a tree.
pub(super) fn rows(
    snapshot: &Snapshot,
    bound: &Bound<'_>,
    access: &Access,
    links: &Links<'_>,
    scanned: &mut u64,
    rest: &mut [Operator<'_>],
    out: &mut Output<'_>,
) -> Result<()> {
    let Some(Stage::Aggregate { aggs, .. }) = bound.stages.first() else { return Ok(()) };
    let mut send = |group: Option<Value<'static>>, n: u64, out: &mut Output<'_>| {
        let counts = aggs.iter().map(|_| Value::Int(n as i64));
        push(rest, &group.into_iter().chain(counts).collect::<Values>(), links, out)
    };
    let tree = snapshot.tree(&tree_name(bound.source, access.column))?;
    if access.count == Count::All {
        let mut total = 0;
        for range in &access.ranges {
            out.budget.step()?;
            total += tree.count(&range.start, range.end.as_deref())?;
        }
        send(None, total, out)?;
        return Ok(());
    }

    let records = snapshot.records(bound.source)?;
    let mut send_group = |group: Group, out: &mut Output<'_>| {
        let bytes = records.get(&keys::record(group.id))?.ok_or_else(damaged_schema)?;
        let field = access.column - 1;
        let value = Reader::new(&bytes, 0).nth(field)?;
        let value = Choices::decode(value, &bound.source.fields[field].ty)?.into_owned();
        send(Some(value), group.rows, out)
    };
    let mut current: Option<Group> = None;
    for range in &access.ranges {
        let end = range.end.as_deref();
        let mut entries = tree.range(&range.start, end, Direction::Forward)?;
        while let Some(entry) = entries.next_entry()? {
            *scanned += 1;
            out.budget.step()?;
            let (value, id) = entry.key().split_last_chunk::<8>().ok_or_else(damaged_schema)?;
            match &mut current {
                Some(group) if group.value == value => {
                    group.rows += 1;
                    if group.rows % READ_FIRST == 0 {
                        // Go to the end of the group. No value is the start of another value, so
                        // this is after the last possible id and before the next group.
                        let after = [value, &[0xFF; 8], &[0]].concat();
                        let stop = end.map_or(&after[..], |end| end.min(&after));
                        group.rows += tree.count(entry.key(), Some(stop))? - 1;
                        entries = tree.range(stop, end, Direction::Forward)?;
                    }
                }
                _ => {
                    let group =
                        Group { value: value.to_vec(), id: u64::from_be_bytes(*id), rows: 1 };
                    if let Some(complete) = current.replace(group)
                        && !send_group(complete, out)?
                    {
                        return Ok(());
                    }
                }
            }
        }
    }
    if let Some(group) = current {
        send_group(group, out)?;
    }
    Ok(())
}

/// Removes the first `left` rows from the ranges of an access path, when the tree has counts.
/// `left` becomes the number of rows that are still to skip.
pub(super) fn skip(
    snapshot: &Snapshot,
    source: &Collection,
    access: &Access,
    left: &mut u64,
) -> Result<Option<Access>> {
    let tree = snapshot.tree(&tree_name(source, access.column))?;
    if !tree.has_counts()? {
        return Ok(None);
    }
    let mut ranges = access.ranges.clone();
    let descending = access.direction == Direction::Reverse;
    if descending {
        ranges.reverse();
    }
    let mut dropped = 0;
    for range in &mut ranges {
        let rows = tree.count(&range.start, range.end.as_deref())?;
        if rows <= *left {
            *left -= rows;
            dropped += 1;
            continue;
        }
        if *left > 0 {
            let before = tree.count(&[], Some(&range.start))?;
            let first = if descending { before + rows - *left } else { before + *left };
            let limit = tree.key_at(first)?.ok_or_else(damaged_schema)?;
            if descending {
                range.end = Some(limit);
            } else {
                range.start = limit;
            }
            *left = 0;
        }
        break;
    }
    ranges.drain(..dropped);
    if descending {
        ranges.reverse();
    }
    Ok(Some(Access { ranges, ..access.clone() }))
}
