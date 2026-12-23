//! The executor. The source pushes each row through the stages.
//!
//! The source row stays in the cached page until a stage must keep it. Thus a
//! filter that rejects a row makes no copy.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lobster_store::Bytes;

use super::QueryOptions;
use super::bind::{Agg, AggFunc, Bound, Stage};
use super::expr::{Expr, Links, Row, binary, overflow};
use super::plan::{Access, row_limit, tree_name};
use crate::database::{Snapshot, damaged_schema};
use crate::error::InputError;
use crate::query::ast::BinaryOp;
use crate::record::Reader;
use crate::{Decimal, Result, Value, keys};

type Values = Vec<Value<'static>>;

/// The rows of a result and the work that they needed.
pub(crate) struct Output {
    pub(crate) rows: Vec<Values>,
    pub(crate) scanned: u64,
    /// `true` when the row limit stopped the query.
    pub(crate) truncated: bool,
    max_rows: usize,
    budget: Budget,
}

/// Stops a query that uses too much time or memory.
struct Budget {
    /// The bytes that the query can still use.
    memory: usize,
    max_memory: usize,
    deadline: Option<(Instant, Duration)>,
    steps: u32,
}

impl Budget {
    fn new(options: &QueryOptions) -> Self {
        // A timeout past the end of the clock is no timeout.
        let deadline = options.timeout.and_then(|t| Some((Instant::now().checked_add(t)?, t)));
        Self { memory: options.max_memory, max_memory: options.max_memory, deadline, steps: 0 }
    }

    /// Counts one row. A look at the clock costs more than a row, so most calls skip it.
    fn step(&mut self) -> Result<()> {
        self.steps = self.steps.wrapping_add(1);
        match self.deadline {
            Some((at, limit)) if self.steps.is_multiple_of(256) && Instant::now() > at => {
                let error = InputError::new(format!("the query took more than {limit:?}"));
                Err(error.hint("filter on an indexed field, or read fewer records").into())
            }
            _ => Ok(()),
        }
    }

    fn take(&mut self, bytes: usize) -> Result<()> {
        self.memory = self.memory.checked_sub(bytes).ok_or_else(|| {
            let limit = self.max_memory >> 20;
            InputError::new(format!("the query needs more than {limit} MiB of memory"))
                .hint("use where or take, or select fewer fields")
        })?;
        Ok(())
    }

    fn give_back(&mut self, bytes: usize) {
        self.memory = self.memory.saturating_add(bytes).min(self.max_memory);
    }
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

pub(crate) fn execute(
    snapshot: &Snapshot,
    bound: &Bound<'_>,
    access: &Access,
    options: &QueryOptions,
) -> Result<Output> {
    let trees = bound.linked.iter().map(|c| snapshot.records(c)).collect::<Result<_>>()?;
    let links = Links::new(trees);
    let mut operators = operators(&bound.stages);
    let budget = Budget::new(options);
    let max_rows = options.max_rows;
    let mut out = Output { rows: Vec::new(), scanned: 0, truncated: false, max_rows, budget };

    let needed = needed_columns(bound);
    let records = snapshot.records(bound.source)?;
    let tree = snapshot.tree(&tree_name(bound.source, access.column))?;
    // The index has the id, so a query that needs no other field skips the record.
    let read_record = needed.iter().skip(1).any(|n| *n);
    let mut row = RecordRow { id: 0, bytes: None, needed: &needed, offsets: Vec::new() };

    let descending = access.direction == lobster_store::Direction::Reverse;
    let count = access.ranges.len();
    'source: for i in 0..count {
        let range = &access.ranges[if descending { count - 1 - i } else { i }];
        let mut entries = tree.range(&range.start, range.end.as_deref(), access.direction)?;
        while let Some(entry) = entries.next_entry()? {
            out.scanned += 1;
            out.budget.step()?;
            row.id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            if read_record {
                let bytes = if access.column == 0 {
                    entry.value()?
                } else {
                    records.get(&keys::record(row.id))?.ok_or_else(damaged_schema)?
                };
                row.load(bytes)?;
            }
            if !push(&mut operators, &row, &links, &mut out)? {
                break 'source;
            }
        }
    }
    finish(&mut operators, &links, &mut out)?;
    Ok(out)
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

/// Finds the source columns that the stages read.
fn needed_columns(bound: &Bound<'_>) -> Vec<bool> {
    let mut needed = vec![false; bound.source.fields.len() + 1];
    let mut mark = |i: usize| needed[i] = true;
    for stage in &bound.stages {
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
    out: &mut Output,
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
                        Some(expr) => state.add(&expr.eval(row, links)?, &mut out.budget)?,
                        None => state.count += 1,
                    }
                }
            }
        }
    }
    Ok(true)
}

/// Sends the rows that a sort or an aggregate kept to the next stages.
fn finish(operators: &mut [Operator<'_>], links: &Links<'_>, out: &mut Output) -> Result<()> {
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
