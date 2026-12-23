//! The planner. It selects how to read the source collection.
//!
//! It turns simple conditions into key ranges and compares the number of rows
//! that each path reads. The B+tree gives this number without statistics.

use lobster_store::Direction;

use super::ast::BinaryOp;
use super::bind::{AggFunc, Bound, Stage};
use super::budget::Work;
use super::exec::needed_columns;
use super::expr::{Expr, Links};
use super::linked;
use crate::database::Snapshot;
use crate::{Collection, Result, Value, keys};

/// The cost of one lookup by id, relative to one step of a scan.
pub(super) const LOOKUP_COST: u64 = 4;
/// The number of rows to read for each result row when a filter remains.
const FILTER_FACTOR: u64 = 10;
/// An index entry costs less than a record.
const INDEX_ONLY_GAIN: u64 = 2;

/// Keys from `start` to before `end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyRange {
    pub(crate) start: Vec<u8>,
    pub(crate) end: Option<Vec<u8>>,
}

impl KeyRange {
    pub(crate) fn all() -> Self {
        Self { start: Vec::new(), end: None }
    }

    /// All index keys with this value.
    pub(super) fn value(value: &Value<'_>) -> Self {
        let mut start = Vec::new();
        keys::encode(value, &mut start);
        Self { end: keys::successor(start.clone()), start }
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
#[derive(Clone)]
pub(crate) struct Access {
    /// The indexed column, or 0 for the records themselves in id order.
    pub(crate) column: usize,
    pub(crate) ranges: Vec<KeyRange>,
    pub(crate) direction: Direction,
    pub(crate) count: Count,
}

/// Whether the keys alone give the result of the first stage, which is then an `agg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    /// The stages need the rows.
    No,
    /// One row with the number of keys.
    All,
    /// One row for each value of the index, with the number of its keys.
    Groups,
}

/// One possible access path, with the filters that it makes unnecessary.
pub(super) struct Candidate {
    pub(super) access: Access,
    pub(super) covers: Vec<usize>,
    pub(super) cost: u64,
    /// How the path found its keys in a linked collection.
    pub(super) from: Option<String>,
}

/// What a planner needs. It can read linked records, within the limits of the query.
pub(crate) struct Planner<'p, 's> {
    pub(crate) snapshot: &'s Snapshot,
    pub(crate) linked: &'p [&'p Collection],
    pub(crate) links: &'p Links<'s>,
    pub(crate) work: &'p mut Work,
}

/// Selects the access path. It removes the filters and the sort that the path makes unnecessary.
pub(crate) fn plan<'s>(
    snapshot: &'s Snapshot,
    bound: &mut Bound<'_>,
    links: &Links<'s>,
    work: &mut Work,
) -> Result<(Access, String)> {
    let source = bound.source;
    if let Some(past) = &links.past {
        // An index and the number of keys know only the records of today.
        let access = Access {
            column: 0,
            ranges: vec![KeyRange::all()],
            direction: Direction::Forward,
            count: Count::No,
        };
        return Ok((access, format!("scan {}{}", source.name, past.describe())));
    }
    let filters = take_filters(&mut bound.stages);
    let mut planner = Planner { snapshot, linked: &bound.linked, links, work };
    let mut best = planner.choose(source, &filters, &bound.stages, 0)?;
    use_order(snapshot, bound, filters.len(), &mut best)?;

    let mut text = describe(source, &best, filters.len() > best.covers.len());
    for (collection, field) in &bound.reverse {
        let field = &collection.fields[*field].name;
        text.push_str(&format!(", has() in index {}.{field}", collection.name));
    }
    let filtered: Vec<Stage> = not_covered(filters, &best.covers).map(Stage::Filter).collect();
    bound.stages.splice(0..0, filtered);
    Ok((best.access, text))
}

fn not_covered(filters: Vec<Expr>, covers: &[usize]) -> impl Iterator<Item = Expr> {
    filters.into_iter().enumerate().filter(|(i, _)| !covers.contains(i)).map(|(_, f)| f)
}

impl Planner<'_, '_> {
    /// Finds the path with the lowest cost for `filters` and the `stages` after them.
    pub(super) fn choose(
        &mut self,
        source: &Collection,
        filters: &[Expr],
        stages: &[Stage],
        depth: usize,
    ) -> Result<Candidate> {
        let mut access = Access {
            column: 0,
            ranges: vec![KeyRange::all()],
            direction: Direction::Forward,
            count: Count::No,
        };
        let rows = self.snapshot.count(source)?;
        let cost = price(source, filters, stages, &mut access, &[], rows);
        let mut best = Candidate { access, covers: Vec::new(), cost, from: None };
        let indexed = |column: usize| column == 0 || source.fields[column - 1].indexed;
        for column in (0..=source.fields.len()).filter(|c| indexed(*c)) {
            if let Some(candidate) = self.candidate(source, filters, stages, column)?
                && candidate.cost < best.cost.max(1)
            {
                best = candidate;
            }
        }
        for column in (1..=source.fields.len()).filter(|c| indexed(*c)) {
            let found = linked::candidate(self, source, filters, stages, column, &best, depth)?;
            best = found.unwrap_or(best);
        }
        Ok(best)
    }

    /// Joins all key ranges that the filters give for one column.
    fn candidate(
        &self,
        source: &Collection,
        filters: &[Expr],
        stages: &[Stage],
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
        let groups = filters.is_empty() && count_mode(stages, column) == Count::Groups;
        let ranges = match ranges {
            Some(ranges) => ranges,
            None if groups => vec![KeyRange::all()],
            None => return Ok(None),
        };
        let tree = self.snapshot.tree(&tree_name(source, column))?;
        let mut rows = 0u64;
        for range in &ranges {
            rows = rows.saturating_add(tree.estimate(&range.start, range.end.as_deref())?);
        }
        let mut access = Access { column, ranges, direction: Direction::Forward, count: Count::No };
        let cost = price(source, filters, stages, &mut access, &covers, rows);
        Ok(Some(Candidate { access, covers, cost, from: None }))
    }
}

/// The cost to read `rows` keys, and their records when a stage needs them. It also selects
/// whether the keys are sufficient to count.
pub(super) fn price(
    source: &Collection,
    filters: &[Expr],
    stages: &[Stage],
    access: &mut Access,
    covers: &[usize],
    rows: u64,
) -> u64 {
    if covers.len() == filters.len() {
        access.count = count_mode(stages, access.column);
    }
    let rest = filters.iter().enumerate().filter(|(i, _)| !covers.contains(i)).map(|(_, f)| f);
    match access.count {
        Count::All => {
            // The tree has the number of keys below each page, so only the ends of a range cost.
            rows.min((access.ranges.len() as u64).saturating_mul(LOOKUP_COST))
        }
        Count::Groups => rows / INDEX_ONLY_GAIN,
        Count::No if access.column == 0 => rows,
        Count::No if needed_columns(source, rest, stages).iter().skip(1).any(|n| *n) => {
            rows.saturating_mul(LOOKUP_COST)
        }
        Count::No => rows / INDEX_ONLY_GAIN,
    }
}

/// Finds an `agg` that needs only the number of keys: `agg count()`, or `group status` before it.
fn count_mode(stages: &[Stage], column: usize) -> Count {
    let Some(Stage::Aggregate { keys, aggs }) = stages.first() else { return Count::No };
    if !aggs.iter().all(|agg| agg.func == AggFunc::Count && agg.arg.is_none()) {
        return Count::No;
    }
    match keys.as_slice() {
        [] => Count::All,
        [Expr::Column(c, hops)] if *c == column && column > 0 && hops.is_empty() => Count::Groups,
        _ => Count::No,
    }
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
            if op == BinaryOp::Ne {
                return not_equal(value, source, column);
            }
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

/// The keys before and after a value. Null is not equal to a value, so its keys are included.
fn not_equal(value: &Value<'_>, source: &Collection, column: usize) -> Option<Vec<KeyRange>> {
    let field = &source.fields[column.checked_sub(1)?];
    if value.is_null() {
        return Some(vec![KeyRange { start: keys::after_nulls(), end: None }]);
    }
    if !value.fits(&field.ty) {
        return None;
    }
    let KeyRange { start, end } = KeyRange::value(value);
    let before = KeyRange { start: Vec::new(), end: Some(start) };
    Some(std::iter::once(before).chain(end.map(|s| KeyRange { start: s, end: None })).collect())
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
        let access = Access { column, ranges: vec![KeyRange::all()], direction, count: Count::No };
        *best = Candidate { access, covers: Vec::new(), cost, from: None };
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

pub(super) fn describe(source: &Collection, best: &Candidate, filtered: bool) -> String {
    let access = &best.access;
    let full = access.ranges == [KeyRange::all()];
    let mut text = match (access.column, full) {
        (0, true) => format!("scan {}", source.name),
        (0, false) => format!("lookup {}.id", source.name),
        (column, _) => format!("index {}.{}", source.name, source.fields[column - 1].name),
    };
    if access.count != Count::No {
        text.insert_str(0, "count ");
    }
    if let Some(from) = &best.from {
        text.push_str(&format!(" from ({from})"));
    }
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
