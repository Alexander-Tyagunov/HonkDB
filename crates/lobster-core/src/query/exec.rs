//! The executor. The source pushes each row through the stages.
//!
//! The source row stays in the cached page until a stage must keep it. Thus a
//! filter that rejects a row makes no copy.

use std::collections::HashMap;

use lobster_store::{Bytes, Direction};

use super::bind::{Agg, AggFunc, Bound, Stage};
use super::budget::{Budget, Work};
use super::expr::{Expr, Links, Row, binary, overflow};
use super::plan::{Access, Count, KeyRange, row_limit, tree_name};
use crate::database::{Snapshot, damaged_schema};
use crate::query::ast::BinaryOp;
use crate::record::Reader;
use crate::{Collection, Decimal, Result, Value, keys};

type Values = Vec<Value<'static>>;

/// The rows of a result.
pub(crate) struct Output<'w> {
    pub(crate) rows: Vec<Values>,
    /// `true` when the row limit stopped the query.
    pub(crate) truncated: bool,
    max_rows: usize,
    budget: &'w mut Budget,
}

fn size(value: &Value<'_>) -> usize {
    let text = match value {
        Value::Str(text) | Value::Json(text) => text.len(),
        _ => 0,
    };
    size_of::<Value<'_>>() + text
}

fn size_of_row(key: &[u8], row: &[Value<'_>]) -> usize {
    size_of::<Values>() + key.len() + row.iter().map(size).sum::<usize>()
}

/// A stage with its working state.
enum Operator<'q> {
    Filter(&'q Expr),
    Project(&'q [Expr]),
    Take(u64),
    Skip(u64),
    Sort { keys: &'q [(Expr, bool)], limit: Option<usize>, rows: Vec<(Vec<u8>, Values)>, seen: u64 },
    Aggregate { keys: &'q [Expr], aggs: &'q [Agg], groups: HashMap<Vec<u8>, Group> },
}

struct Group {
    keys: Values,
    states: Vec<AggState>,
}

pub(crate) fn execute<'w>(
    snapshot: &Snapshot,
    bound: &Bound<'_>,
    access: &Access,
    links: &Links<'_>,
    work: &'w mut Work,
    max_rows: usize,
) -> Result<Output<'w>> {
    let mut operators = operators(&bound.stages);
    let Work { scanned, budget } = work;
    let mut out = Output { rows: Vec::new(), truncated: false, max_rows, budget };
    if access.count != Count::No {
        // The keys give the rows of the first stage, so the next stages get them directly.
        let rest = operators.get_mut(1..).unwrap_or_default();
        count(snapshot, bound, access, links, scanned, rest, &mut out)?;
        finish(rest, links, &mut out)?;
        return Ok(out);
    }
    let needed = needed_columns(bound.source, std::iter::empty(), &bound.stages);
    scan(snapshot, bound.source, access, &needed, |row| {
        *scanned += 1;
        out.budget.step()?;
        push(&mut operators, row, links, &mut out)
    })?;
    finish(&mut operators, links, &mut out)?;
    Ok(out)
}

/// The memory for one id that the planner finds: a key range with its two keys.
const ID_SIZE: usize = size_of::<KeyRange>() + 64;

/// Collects the ids of the records that match all `filters`, in key order. It returns `None`
/// when there are more than `limit`, or more than the memory of the query holds.
pub(crate) fn matching_ids(
    snapshot: &Snapshot,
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
    snapshot: &Snapshot,
    source: &Collection,
    access: &Access,
    needed: &[bool],
    mut visit: impl FnMut(&RecordRow<'_>) -> Result<bool>,
) -> Result<()> {
    let records = snapshot.records(source)?;
    let tree = snapshot.tree(&tree_name(source, access.column))?;
    // The index has the id, so a query that needs no other field skips the record.
    let read_record = needed.iter().skip(1).any(|n| *n);
    let mut row = RecordRow { id: 0, bytes: None, needed, offsets: Vec::new() };

    let descending = access.direction == Direction::Reverse;
    let count = access.ranges.len();
    for i in 0..count {
        let range = &access.ranges[if descending { count - 1 - i } else { i }];
        let mut entries = tree.range(&range.start, range.end.as_deref(), access.direction)?;
        while let Some(entry) = entries.next_entry()? {
            row.id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            if read_record {
                let bytes = if access.column == 0 {
                    entry.value()?
                } else {
                    records.get(&keys::record(row.id))?.ok_or_else(damaged_schema)?
                };
                row.load(bytes)?;
            }
            if !visit(&row)? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Makes the rows of an `agg count()` from the keys of a tree.
fn count(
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
            if *range == KeyRange::all() {
                total += tree.len();
                continue;
            }
            let end = range.end.as_deref();
            let mut entries = tree.range(&range.start, end, Direction::Forward)?;
            while let Some(n) = entries.skip_page()? {
                out.budget.step()?;
                total += n;
            }
        }
        send(None, total, out)?;
        return Ok(());
    }
    let records = snapshot.records(bound.source)?;
    // The key of the current group without the id, one of its ids, and its number of rows.
    let mut group: Option<(Vec<u8>, u64, u64)> = None;
    let value = |id: u64| -> Result<Value<'static>> {
        let bytes = records.get(&keys::record(id))?.ok_or_else(damaged_schema)?;
        Ok(Reader::new(&bytes, 0).nth(access.column - 1)?.into_owned())
    };
    for range in &access.ranges {
        let end = range.end.as_deref();
        let mut entries = tree.range(&range.start, end, Direction::Forward)?;
        while let Some(entry) = entries.next_entry()? {
            *scanned += 1;
            out.budget.step()?;
            let (key, id) = entry.key().split_last_chunk::<8>().ok_or_else(damaged_schema)?;
            match &mut group {
                Some((current, _, n)) if current == key => *n += 1,
                _ => {
                    let next = (key.to_vec(), u64::from_be_bytes(*id), 1);
                    if let Some((_, id, n)) = group.replace(next)
                        && !send(Some(value(id)?), n, out)?
                    {
                        return Ok(());
                    }
                }
            }
        }
    }
    if let Some((_, id, n)) = group {
        send(Some(value(id)?), n, out)?;
    }
    Ok(())
}

/// A record in its page. It finds the needed fields once and decodes them on demand.
struct RecordRow<'q> {
    id: u64,
    bytes: Option<Bytes>,
    /// For each column, whether a stage reads it.
    needed: &'q [bool],
    /// The position of each field in `bytes`.
    offsets: Vec<usize>,
}

impl RecordRow<'_> {
    fn load(&mut self, bytes: Bytes) -> Result<()> {
        self.offsets.clear();
        let last = self.needed.iter().rposition(|n| *n).unwrap_or(0);
        let mut reader = Reader::new(&bytes, 0);
        for _ in 0..last {
            self.offsets.push(reader.position());
            reader.skip()?;
        }
        self.bytes = Some(bytes);
        Ok(())
    }
}

impl Row for RecordRow<'_> {
    fn column(&self, i: usize) -> Result<Value<'_>> {
        let Some(field) = i.checked_sub(1) else { return Ok(Value::Int(self.id as i64)) };
        match (&self.bytes, self.offsets.get(field)) {
            (Some(bytes), Some(&at)) => Reader::new(bytes, at).value(),
            _ => Ok(Value::Null),
        }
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
        Stage::Aggregate { keys, aggs } => {
            let mut groups = HashMap::new();
            if keys.is_empty() {
                // Without keys there is always one result row.
                groups.insert(Vec::new(), Group::new(Vec::new(), aggs));
            }
            Operator::Aggregate { keys, aggs, groups }
        }
    }
}

/// Sends a row through the operators. Returns `false` when no more rows are necessary.
fn push(
    operators: &mut [Operator<'_>],
    row: &impl Row,
    links: &Links<'_>,
    out: &mut Output<'_>,
) -> Result<bool> {
    let Some((first, rest)) = operators.split_first_mut() else {
        if out.rows.len() >= out.max_rows {
            out.truncated = true;
            return Ok(false);
        }
        let row = row.to_values()?;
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
        Operator::Aggregate { keys, aggs, groups } => {
            let mut key = Vec::new();
            for expr in *keys {
                keys::encode(&expr.eval(row, links)?, &mut key);
            }
            if !groups.contains_key(&key) {
                let values = keys.iter().map(|e| e.eval(row, links).map(Value::into_owned));
                let group = Group::new(values.collect::<Result<_>>()?, aggs);
                let states = aggs.len() * size_of::<AggState>();
                out.budget.take(size_of_row(&key, &group.keys) + states)?;
                groups.insert(key.clone(), group);
            }
            if let Some(group) = groups.get_mut(&key) {
                for (agg, state) in aggs.iter().zip(&mut group.states) {
                    match &agg.arg {
                        Some(expr) => state.add(&expr.eval(row, links)?, out.budget)?,
                        None => state.count += 1,
                    }
                }
            }
        }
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
        Operator::Aggregate { groups, .. } => {
            let mut sorted: Vec<_> = groups.drain().collect();
            sorted.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            for (key, group) in sorted {
                out.budget.step()?;
                out.budget.give_back(size_of_row(&key, &group.keys));
                let mut row = group.keys;
                for state in group.states {
                    row.push(state.finish()?);
                }
                if !push(rest, &row, links, out)? {
                    break;
                }
            }
        }
        _ => {}
    }
    finish(rest, links, out)
}

struct AggState {
    func: AggFunc,
    /// The number of values that are not null.
    count: i64,
    /// The sum, the lowest value or the highest value.
    value: Value<'static>,
}

impl Group {
    fn new(keys: Values, aggs: &[Agg]) -> Self {
        let state = |agg: &Agg| AggState { func: agg.func, count: 0, value: Value::Null };
        Self { keys, states: aggs.iter().map(state).collect() }
    }
}

impl AggState {
    fn add(&mut self, value: &Value<'_>, budget: &mut Budget) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        self.count += 1;
        let replace = match self.func {
            AggFunc::Count => return Ok(()),
            AggFunc::Sum | AggFunc::Avg => {
                if !self.value.is_null() {
                    self.value = binary(BinaryOp::Add, &self.value, value)?;
                    return Ok(());
                }
                true
            }
            AggFunc::Min => self.value.is_null() || value.compare(&self.value).is_lt(),
            AggFunc::Max => self.value.is_null() || value.compare(&self.value).is_gt(),
        };
        if replace {
            budget.give_back(size(&self.value));
            budget.take(size(value))?;
            self.value = value.clone().into_owned();
        }
        Ok(())
    }

    fn finish(self) -> Result<Value<'static>> {
        match (self.func, self.value) {
            (AggFunc::Count, _) => Ok(Value::Int(self.count)),
            (AggFunc::Sum, Value::Null) => Ok(Value::Int(0)),
            (AggFunc::Avg, Value::Decimal(sum)) => {
                let avg = sum.checked_div(Decimal::from(self.count));
                avg.map(Value::Decimal).ok_or_else(overflow)
            }
            (AggFunc::Avg, sum) => binary(BinaryOp::Div, &sum, &Value::Int(self.count)),
            (_, value) => Ok(value),
        }
    }
}
