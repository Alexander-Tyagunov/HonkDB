//! The planner. It selects how to read the source collection.
//!
//! It turns simple conditions into key ranges and compares the number of rows
//! that each path reads. The B+tree gives this number without statistics.

use lobster_store::Direction;

use super::ast::BinaryOp;
use super::bind::{Bound, Stage};
use super::expr::Expr;
use crate::database::Snapshot;
use crate::{Collection, Result, Value, keys};

/// The cost of one lookup by id, relative to one step of a scan.
const LOOKUP_COST: u64 = 4;
/// The number of rows to read for each result row when a filter remains.
const FILTER_FACTOR: u64 = 10;

/// Keys from `start` to before `end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyRange {
    pub(crate) start: Vec<u8>,
    pub(crate) end: Option<Vec<u8>>,
}

impl KeyRange {
    fn all() -> Self {
        Self { start: Vec::new(), end: None }
    }

    fn intersect(self, other: Self) -> Self {
        let end = match (self.end, other.end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Self { start: self.start.max(other.start), end }
    }
}

/// How to read the source collection.
pub(crate) struct Access {
    /// The indexed column, or 0 for the records themselves in id order.
    pub(crate) column: usize,
    pub(crate) ranges: Vec<KeyRange>,
    pub(crate) direction: Direction,
}

/// One possible access path, with the filters that it makes unnecessary.
struct Candidate {
    access: Access,
    covers: Vec<usize>,
    cost: u64,
}

/// Selects the access path. It removes the filters and the sort that the path makes unnecessary.
pub(crate) fn plan(snapshot: &Snapshot, bound: &mut Bound<'_>) -> Result<(Access, String)> {
    let source = bound.source;
    let filters = take_filters(&mut bound.stages);
    let mut best = Candidate {
        access: Access { column: 0, ranges: vec![KeyRange::all()], direction: Direction::Forward },
        covers: Vec::new(),
        cost: snapshot.count(source)?,
    };
    for column in 0..=source.fields.len() {
        if column > 0 && !source.fields[column - 1].indexed {
            continue;
        }
        if let Some(candidate) = candidate(snapshot, source, &filters, column)?
            && candidate.cost < best.cost.max(1)
        {
            best = candidate;
        }
    }
    use_order(snapshot, bound, filters.len(), &mut best)?;

    let mut position = 0;
    let rest = filters.into_iter().filter(|_| {
        position += 1;
        !best.covers.contains(&(position - 1))
    });
    let filtered: Vec<Stage> = rest.map(Stage::Filter).collect();
    let text = describe(source, &best, !filtered.is_empty());
    bound.stages.splice(0..0, filtered);
    Ok((best.access, text))
}

/// Takes the leading filters and splits them at each `and`.
fn take_filters(stages: &mut Vec<Stage>) -> Vec<Expr> {
    fn split(expr: Expr, out: &mut Vec<Expr>) {
        match expr {
            Expr::Binary(BinaryOp::And, l, r) => {
                split(*l, out);
                split(*r, out);
            }
            other => out.push(other),
        }
    }
    let leading = stages.iter().take_while(|s| matches!(s, Stage::Filter(_))).count();
    let mut filters = Vec::new();
    for stage in stages.drain(..leading) {
        if let Stage::Filter(expr) = stage {
            split(expr, &mut filters);
        }
    }
    filters
}

/// Joins all key ranges that the filters give for one column.
fn candidate(
    snapshot: &Snapshot,
    source: &Collection,
    filters: &[Expr],
    column: usize,
) -> Result<Option<Candidate>> {
    let mut covers = Vec::new();
    let mut ranges: Option<Vec<KeyRange>> = None;
    for (i, filter) in filters.iter().enumerate() {
        let Some(new) = key_ranges(filter, source, column) else { continue };
        ranges = Some(match (ranges, new) {
            (None, new) => new,
            // Two lists do not combine. The second one stays as a filter.
            (Some(old), new) if old.len() != 1 && new.len() != 1 => {
                ranges = Some(old);
                continue;
            }
            (Some(old), new) => old
                .iter()
                .flat_map(|a| new.iter().map(|b| a.clone().intersect(b.clone())))
                .collect(),
        });
        covers.push(i);
    }
    let Some(ranges) = ranges else { return Ok(None) };
    let tree = snapshot.tree(&tree_name(source, column))?;
    let mut rows = 0u64;
    for range in &ranges {
        rows = rows.saturating_add(tree.estimate(&range.start, range.end.as_deref())?);
    }
    let cost = if column == 0 { rows } else { rows.saturating_mul(LOOKUP_COST) };
    let access = Access { column, ranges, direction: Direction::Forward };
    Ok(Some(Candidate { access, covers, cost }))
}

/// The tree for a column: the records for the id, or an index.
pub(crate) fn tree_name(source: &Collection, column: usize) -> String {
    match column.checked_sub(1) {
        Some(field) => source.index_tree(field),
        None => source.records_tree(),
    }
}

/// Changes a condition on `column` to key ranges with exactly the same meaning.
/// The ranges are in key order and do not overlap.
fn key_ranges(filter: &Expr, source: &Collection, column: usize) -> Option<Vec<KeyRange>> {
    let is_column =
        |e: &Expr| matches!(e, Expr::Column(c, hops) if *c == column && hops.is_empty());
    match filter {
        Expr::Binary(op, l, r) => {
            let (op, value) = match (&**l, &**r) {
                (l, Expr::Const(value)) if is_column(l) => (*op, value),
                (Expr::Const(value), r) if is_column(r) => (op.flipped()?, value),
                _ => return None,
            };
            compare_range(op, value, source, column).map(|range| vec![range])
        }
        Expr::In(inner, values) if is_column(inner) => {
            let mut ranges: Vec<KeyRange> = values
                .iter()
                .map(|value| compare_range(BinaryOp::Eq, value, source, column))
                .collect::<Option<_>>()?;
            ranges.sort_unstable_by(|a, b| a.start.cmp(&b.start));
            ranges.dedup();
            Some(ranges)
        }
        _ => None,
    }
}

fn compare_range(
    op: BinaryOp,
    value: &Value<'_>,
    source: &Collection,
    column: usize,
) -> Option<KeyRange> {
    let Some(field) = column.checked_sub(1) else { return id_range(op, value) };
    // A key of another type has a different layout: `quantity > 1.5` must use the filter.
    if !value.fits(&source.fields[field].ty) {
        return None;
    }
    if op == BinaryOp::StartsWith {
        let Value::Str(prefix) = value else { return None };
        let start = keys::string_prefix(prefix);
        return Some(KeyRange { end: keys::successor(start.clone()), start });
    }
    let mut key = Vec::new();
    keys::encode(value, &mut key);
    if value.is_null() && op != BinaryOp::Eq {
        return None;
    }
    let after = keys::successor(key.clone());
    let (start, end) = match op {
        BinaryOp::Eq => (key, after),
        BinaryOp::Lt => (keys::after_nulls(), Some(key)),
        BinaryOp::Le => (keys::after_nulls(), after),
        BinaryOp::Gt => (after?, None),
        BinaryOp::Ge => (key, None),
        _ => return None,
    };
    Some(KeyRange { start, end })
}

fn id_range(op: BinaryOp, value: &Value<'_>) -> Option<KeyRange> {
    let Value::Int(id) = value else { return None };
    // An id is never negative, so a negative limit is the same as zero.
    let key = |id: i64| keys::record(id.max(0) as u64).to_vec();
    let next = id.saturating_add(1);
    let (start, end) = match op {
        BinaryOp::Eq => (key(*id), Some(key(next))),
        BinaryOp::Lt => (Vec::new(), Some(key(*id))),
        BinaryOp::Le => (Vec::new(), Some(key(next))),
        BinaryOp::Gt => (key(next), None),
        BinaryOp::Ge => (key(*id), None),
        _ => return None,
    };
    Some(KeyRange { start, end })
}

/// Uses the key order for the sort stage when this is possible and less expensive.
fn use_order(
    snapshot: &Snapshot,
    bound: &mut Bound<'_>,
    filters: usize,
    best: &mut Candidate,
) -> Result<()> {
    let Some(Stage::Sort(sort)) = bound.stages.first() else { return Ok(()) };
    let [(Expr::Column(column, hops), descending)] = sort.as_slice() else { return Ok(()) };
    let (column, descending) = (*column, *descending);
    if !hops.is_empty() {
        return Ok(());
    }
    let direction = if descending { Direction::Reverse } else { Direction::Forward };
    let in_order = best.access.column == column && best.access.ranges.len() == 1;
    if !in_order {
        let indexed = column == 0 || bound.source.fields[column - 1].indexed;
        let Some(limit) = row_limit(&bound.stages[1..]) else { return Ok(()) };
        let factor = if filters > 0 { FILTER_FACTOR } else { 1 };
        let cost = limit.saturating_mul(LOOKUP_COST * factor);
        if !indexed || cost >= best.cost || snapshot.count(bound.source)? <= limit {
            return Ok(());
        }
        let access = Access { column, ranges: vec![KeyRange::all()], direction };
        *best = Candidate { access, covers: Vec::new(), cost };
    }
    best.access.direction = direction;
    bound.stages.remove(0);
    Ok(())
}

/// The number of rows that `take`, or `skip` and `take`, need from the stage before them.
pub(crate) fn row_limit(stages: &[Stage]) -> Option<u64> {
    match stages {
        [Stage::Take(n), ..] => Some(*n),
        [Stage::Skip(skip), Stage::Take(n), ..] => Some(skip.saturating_add(*n)),
        _ => None,
    }
}

fn describe(source: &Collection, best: &Candidate, filtered: bool) -> String {
    let access = &best.access;
    let full = access.ranges == [KeyRange::all()];
    let mut text = match (access.column, full) {
        (0, true) => format!("scan {}", source.name),
        (0, false) => format!("lookup {}.id", source.name),
        (column, _) => format!("index {}.{}", source.name, source.fields[column - 1].name),
    };
    if access.ranges.len() > 1 {
        text.push_str(&format!(" ({} ranges)", access.ranges.len()));
    }
    if access.direction == Direction::Reverse {
        text.push_str(" in reverse");
    }
    if filtered {
        text.push_str(", then filter");
    }
    text
}
