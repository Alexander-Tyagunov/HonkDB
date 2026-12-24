//! The executor. The source pushes each row through the stages.
//!
//! The source row stays in the cached page until a stage must keep it. Thus a
//! filter that rejects a row makes no copy.

use lobster_store::Direction;

use super::bind::{Bound, Column, Stage};
use super::budget::{Budget, Work};
use super::count;
use super::expr::{Expr, Links, Row};
use super::group::Groups;
use super::plan::{Access, Count, KeyRange, row_limit, tree_name};
use crate::database::{View, damaged_schema};
use crate::record::Reader;
use crate::{Appointment, Choices, Collection, Field, File, Result, Value, keys};

pub(super) type Values = Vec<Value<'static>>;

/// Gets the rows of a query one after the other, so the result needs no memory.
pub trait RowSink {
    /// The columns, before the first row.
    fn columns(&mut self, columns: &[Column]) -> Result<()>;

    /// One row. An error stops the query.
    fn row(&mut self, row: Vec<Value<'static>>) -> Result<()>;
}

/// The rows of a result.
pub(crate) struct Output<'w> {
    pub(crate) rows: Vec<Values>,
    /// Gets the rows in place of `rows`.
    sink: Option<&'w mut dyn RowSink>,
    /// The number of rows.
    pub(crate) count: usize,
    /// `true` when the row limit stopped the query.
    pub(crate) truncated: bool,
    max_rows: usize,
    pub(super) budget: &'w mut Budget,
}

pub(super) fn size(value: &Value<'_>) -> usize {
    let text = match value {
        Value::Str(text) | Value::Json(text) | Value::Choice(_, text) => text.len(),
        Value::File(file) => size_of::<File>() + file.name().len() + file.media_type().len(),
        Value::Appointment(_) => size_of::<Appointment>(),
        _ => 0,
    };
    size_of::<Value<'_>>() + text
}

pub(super) fn size_of_row(key: &[u8], row: &[Value<'_>]) -> usize {
    size_of::<Values>() + key.len() + row.iter().map(size).sum::<usize>()
}

/// A stage with its working state.
pub(super) enum Operator<'q> {
    Filter(&'q Expr),
    Project(&'q [Expr]),
    Take(u64),
    Skip(u64),
    Sort { keys: &'q [(Expr, bool)], limit: Option<usize>, rows: Vec<(Vec<u8>, Values)>, seen: u64 },
    Aggregate(Box<Groups<'q>>),
}

pub(crate) fn execute<'w>(
    snapshot: &dyn View,
    bound: &Bound<'_>,
    access: &Access,
    links: &Links<'_>,
    work: &'w mut Work,
    max_rows: usize,
    sink: Option<&'w mut dyn RowSink>,
) -> Result<Output<'w>> {
    let mut operators = operators(&bound.stages);
    let Work { scanned, budget } = work;
    let mut out = Output { rows: Vec::new(), sink, count: 0, truncated: false, max_rows, budget };
    if access.count != Count::No {
        // The keys give the rows of the first stage, so the next stages get them directly.
        let rest = operators.get_mut(1..).unwrap_or_default();
        count::rows(snapshot, bound, access, links, scanned, rest, &mut out)?;
        finish(rest, links, &mut out)?;
        return Ok(out);
    }
    let needed = needed_columns(bound.source, std::iter::empty(), &bound.stages);
    // A `skip` directly after the source does not read the rows that it drops.
    let shorter = match operators.first_mut() {
        Some(Operator::Skip(left)) if links.past.is_none() => {
            count::skip(snapshot, bound.source, access, left)?
        }
        _ => None,
    };
    let access = shorter.as_ref().unwrap_or(access);
    let mut visit = |row: &RecordRow<'_>| {
        *scanned += 1;
        out.budget.step()?;
        push(&mut operators, row, links, &mut out)
    };
    if let Some(past) = &links.past {
        let last = needed.iter().rposition(|n| *n).unwrap_or(0);
        let mut offsets = Vec::with_capacity(last + 1);
        let (records, fields) = (snapshot.records(bound.source)?, &bound.source.fields);
        past.scan(&records, bound.source, |id, bytes| {
            find_fields(bytes, last, &mut offsets)?;
            visit(&RecordRow { fields, id, bytes, needed: &needed, offsets: &offsets })
        })?;
    } else {
        scan(snapshot, bound.source, access, &needed, visit)?;
    }
    finish(&mut operators, links, &mut out)?;
    Ok(out)
}

/// The memory for one id that the planner finds: a key range with its two keys.
const ID_SIZE: usize = size_of::<KeyRange>() + 64;

/// Collects the ids of the records that match all `filters`, in key order. It returns `None`
/// when there are more than `limit`, or more than the memory of the query holds.
pub(crate) fn matching_ids(
    snapshot: &dyn View,
    source: &Collection,
    access: &Access,
    filters: &[Expr],
    links: &Links<'_>,
    work: &mut Work,
    limit: usize,
) -> Result<Option<Vec<u64>>> {
    let mut ids = Vec::new();
    let mut complete = true;
    let id_only = [Stage::Project(Vec::new())];
    let needed = needed_columns(source, filters.iter(), &id_only);
    scan(snapshot, source, access, &needed, |row| {
        work.scanned += 1;
        work.budget.step()?;
        for filter in filters {
            if !filter.is_true(row, links)? {
                return Ok(true);
            }
        }
        // Without sufficient memory, the planner uses another path.
        complete = ids.len() < limit && work.budget.take(ID_SIZE).is_ok();
        if complete {
            ids.push(row.id);
        }
        Ok(complete)
    })?;
    if !complete {
        work.budget.give_back(ids.len() * ID_SIZE);
    }
    ids.sort_unstable();
    Ok(complete.then_some(ids))
}

/// Reads the rows of an access path until `visit` returns `false`.
fn scan(
    snapshot: &dyn View,
    source: &Collection,
    access: &Access,
    needed: &[bool],
    mut visit: impl FnMut(&RecordRow<'_>) -> Result<bool>,
) -> Result<()> {
    let records = snapshot.records(source)?;
    let tree = snapshot.tree(&tree_name(source, access.column))?;
    // The index has the id, so a query that needs no other field skips the record.
    let read_record = needed.iter().skip(1).any(|n| *n);
    let last = needed.iter().rposition(|n| *n).unwrap_or(0);
    let mut offsets = Vec::with_capacity(last + 1);

    let descending = access.direction == Direction::Reverse;
    let count = access.ranges.len();
    for i in 0..count {
        let range = &access.ranges[if descending { count - 1 - i } else { i }];
        let mut entries = tree.range(&range.start, range.end.as_deref(), access.direction)?;
        while let Some(entry) = entries.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let long;
            let bytes = if !read_record {
                &[]
            } else if access.column == 0
                && let Some(bytes) = entry.short_value()
            {
                bytes
            } else {
                long = match access.column {
                    0 => entry.value()?,
                    _ => records.get(&keys::record(id))?.ok_or_else(damaged_schema)?,
                };
                &long[..]
            };
            find_fields(bytes, last, &mut offsets)?;
            let row = RecordRow { fields: &source.fields, id, bytes, needed, offsets: &offsets };
            if !visit(&row)? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// A record in its page. It finds the needed fields once and decodes them on demand.
struct RecordRow<'q> {
    fields: &'q [Field],
    id: u64,
    bytes: &'q [u8],
    /// For each column, whether a stage reads it.
    needed: &'q [bool],
    /// The position of each field in `bytes`, up to the end of the last one that a stage reads.
    offsets: &'q [usize],
}

/// Finds the positions of the first `count` fields.
fn find_fields(bytes: &[u8], count: usize, offsets: &mut Vec<usize>) -> Result<()> {
    offsets.clear();
    let mut reader = Reader::new(bytes, 0);
    for _ in 0..count {
        offsets.push(reader.position());
        reader.skip()?;
    }
    offsets.push(reader.position());
    Ok(())
}

impl Row for RecordRow<'_> {
    fn column(&self, i: usize) -> Result<Value<'_>> {
        let Some(field) = i.checked_sub(1) else { return Ok(Value::Int(self.id as i64)) };
        let Some(&at) = self.offsets.get(field) else { return Ok(Value::Null) };
        Choices::decode(Reader::new(self.bytes, at).value()?, &self.fields[field].ty)
    }

    fn stored(&self, i: usize) -> Option<&[u8]> {
        let field = i.checked_sub(1)?;
        self.bytes.get(*self.offsets.get(field)?..*self.offsets.get(field + 1)?)
    }

    fn to_values(&self) -> Result<Values> {
        let read = |(i, needed): (usize, &bool)| {
            if *needed { self.column(i).map(Value::into_owned) } else { Ok(Value::Null) }
        };
        self.needed.iter().enumerate().map(read).collect()
    }
}

/// Finds the source columns that the filters and the stages read.
pub(crate) fn needed_columns<'e>(
    source: &Collection,
    filters: impl Iterator<Item = &'e Expr>,
    stages: &[Stage],
) -> Vec<bool> {
    let mut needed = vec![false; source.fields.len() + 1];
    let mut mark = |i: usize| needed[i] = true;
    filters.for_each(|expr| expr.columns(&mut mark));
    for stage in stages {
        match stage {
            Stage::Filter(expr) => expr.columns(&mut mark),
            Stage::Sort(keys) => keys.iter().for_each(|(expr, _)| expr.columns(&mut mark)),
            Stage::Take(_) | Stage::Skip(_) => {}
            Stage::Project(exprs) => {
                exprs.iter().for_each(|expr| expr.columns(&mut mark));
                return needed;
            }
            Stage::Aggregate { keys, aggs } => {
                let args = aggs.iter().filter_map(|agg| agg.arg.as_ref());
                keys.iter().chain(args).for_each(|expr| expr.columns(&mut mark));
                return needed;
            }
        }
    }
    // No stage selects columns, so the result has all of them.
    vec![true; needed.len()]
}

fn operators(stages: &[Stage]) -> Vec<Operator<'_>> {
    (0..stages.len()).map(|i| operator(&stages[i], &stages[i + 1..])).collect()
}

fn operator<'q>(stage: &'q Stage, next: &[Stage]) -> Operator<'q> {
    match stage {
        Stage::Filter(expr) => Operator::Filter(expr),
        Stage::Project(exprs) => Operator::Project(exprs),
        Stage::Take(n) => Operator::Take(*n),
        Stage::Skip(n) => Operator::Skip(*n),
        Stage::Sort(keys) => {
            // With a limit after the sort, only the first rows stay in memory.
            let limit = row_limit(next).and_then(|n| usize::try_from(n).ok());
            Operator::Sort { keys, limit, rows: Vec::new(), seen: 0 }
        }
        Stage::Aggregate { keys, aggs } => Operator::Aggregate(Box::new(Groups::new(keys, aggs))),
    }
}

/// Sends a row through the operators. Returns `false` when no more rows are necessary.
pub(super) fn push(
    operators: &mut [Operator<'_>],
    row: &impl Row,
    links: &Links<'_>,
    out: &mut Output<'_>,
) -> Result<bool> {
    let Some((first, rest)) = operators.split_first_mut() else {
        if out.count >= out.max_rows {
            out.truncated = true;
            return Ok(false);
        }
        let row = row.to_values()?;
        out.count += 1;
        if let Some(sink) = &mut out.sink {
            sink.row(row)?;
            return Ok(true);
        }
        out.budget.take(size_of_row(&[], &row))?;
        out.rows.push(row);
        return Ok(true);
    };
    match first {
        Operator::Filter(expr) => {
            if expr.is_true(row, links)? {
                return push(rest, row, links, out);
            }
        }
        Operator::Project(exprs) => {
            let values = exprs.iter().map(|e| e.eval(row, links).map(Value::into_owned));
            return push(rest, &values.collect::<Result<Values>>()?, links, out);
        }
        Operator::Take(left) => {
            let Some(after) = left.checked_sub(1) else { return Ok(false) };
            *left = after;
            return Ok(push(rest, row, links, out)? && after > 0);
        }
        Operator::Skip(left) => match left.checked_sub(1) {
            Some(after) => *left = after,
            None => return push(rest, row, links, out),
        },
        Operator::Sort { keys, limit, rows, seen } => {
            let mut key = Vec::new();
            for (expr, descending) in *keys {
                let start = key.len();
                keys::encode(&expr.eval(row, links)?, &mut key);
                if *descending {
                    key[start..].iter_mut().for_each(|b| *b = !*b);
                }
            }
            // The row number keeps equal rows in their source order.
            key.extend_from_slice(&seen.to_be_bytes());
            *seen += 1;
            let row = row.to_values()?;
            out.budget.take(size_of_row(&key, &row))?;
            rows.push((key, row));
            if let Some(limit) = *limit
                && rows.len() >= limit.saturating_mul(2).max(1024)
            {
                rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                let dropped = rows.drain(limit..).map(|(key, row)| size_of_row(&key, &row));
                out.budget.give_back(dropped.sum());
            }
        }
        Operator::Aggregate(groups) => groups.add(row, links, out.budget)?,
    }
    Ok(true)
}

/// Sends the rows that a sort or an aggregate kept to the next stages.
fn finish(operators: &mut [Operator<'_>], links: &Links<'_>, out: &mut Output<'_>) -> Result<()> {
    let Some((first, rest)) = operators.split_first_mut() else { return Ok(()) };
    match first {
        Operator::Sort { rows, .. } => {
            rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            for (key, row) in rows.drain(..) {
                out.budget.step()?;
                out.budget.give_back(size_of_row(&key, &row));
                if !push(rest, &row, links, out)? {
                    break;
                }
            }
        }
        Operator::Aggregate(groups) => {
            for row in groups.finish() {
                let (size, row) = row?;
                out.budget.step()?;
                out.budget.give_back(size);
                if !push(rest, &row, links, out)? {
                    break;
                }
            }
        }
        _ => {}
    }
    finish(rest, links, out)
}
