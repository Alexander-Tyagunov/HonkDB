//! Filters over a link: `orders | where customer.country = "DE"`.
//!
//! The simple way reads the customer of each order. This module finds the customers first, and
//! then their orders in the index of the link. It does so only when this is less work.

use lobster_store::Direction;

use super::ast::BinaryOp;
use super::bind::Stage;
use super::exec::matching_ids;
use super::expr::Expr;
use super::plan::{
    Access, Candidate, Count, KeyRange, LOOKUP_COST, Planner, describe, price, row_limit, tree_name,
};
use crate::{Collection, Result, Value};

/// The number of links that a path can follow in this way: `item.order.customer.country`.
const MAX_LINKS: usize = 4;
/// The cost to go to the place of one id in the index of the link.
const ID_COST: u64 = 2 * LOOKUP_COST;

/// The number of ids to look at for the estimate of the rows. It comes from equal steps over all
/// ids when there are more.
const MAX_ESTIMATES: usize = 256;

/// Finds the keys of the link `column` whose linked record matches the filters. It returns
/// `None` when another path is better than this one.
pub(super) fn candidate(
    planner: &mut Planner<'_, '_>,
    source: &Collection,
    filters: &[Expr],
    stages: &[Stage],
    column: usize,
    best: &Candidate,
    depth: usize,
) -> Result<Option<Candidate>> {
    let mut target = None;
    let mut covers = Vec::new();
    let mut inner = Vec::new();
    for (i, filter) in filters.iter().enumerate() {
        if let Some(filter) = on_target(filter, column, &mut target) {
            covers.push(i);
            inner.push(filter);
        }
    }
    let Some(target) = target.filter(|_| depth < MAX_LINKS) else { return Ok(None) };
    let target = planner.linked[target];
    if planner.links.is_limited(target) {
        // The search would find records that the client cannot see.
        return Ok(None);
    }

    // The search for the ids happens before it is clear that it helps. Thus it must be small in
    // comparison to the best path.
    let limit = row_limit(stages);
    let id_only = [Stage::Project(Vec::new())];
    let path = planner.choose(target, &inner, &id_only, depth + 1)?;
    if path.cost.saturating_mul(2) > best.cost {
        return Ok(None);
    }
    let rest: Vec<Expr> = {
        let keep = |(i, _): &(usize, &Expr)| !path.covers.contains(i);
        inner.iter().enumerate().filter(keep).map(|(_, f)| f.clone()).collect()
    };
    let mut max_ids = best.cost / ID_COST;
    if let Some(limit) = limit {
        // With many matches, a scan finds `limit` rows before this search ends.
        let all = planner.snapshot.count(target)?;
        max_ids = max_ids.min(limit.saturating_mul(all) / path.cost.max(1));
    }
    let max_ids = usize::try_from(max_ids).unwrap_or(usize::MAX);
    let ids = matching_ids(
        planner.snapshot,
        target,
        &path.access,
        &rest,
        planner.links,
        planner.work,
        max_ids,
    )?;
    let Some(ids) = ids else { return Ok(None) };

    // A record without a link has null for each field of the linked record.
    let nulls = vec![Value::Null; target.fields.len() + 1];
    let mut null_matches = true;
    for filter in &inner {
        null_matches &= filter.is_true(&nulls, planner.links)?;
    }
    let null = null_matches.then_some(Value::Null);
    let values = null.into_iter().chain(ids.iter().map(|id| Value::Int(*id as i64)));
    let ranges: Vec<KeyRange> = values.map(|value| KeyRange::value(&value)).collect();

    let tree = planner.snapshot.tree(&tree_name(source, column))?;
    let step = ranges.len().div_ceil(MAX_ESTIMATES).max(1);
    let mut rows = 0u64;
    for range in ranges.iter().step_by(step) {
        rows = rows.saturating_add(tree.estimate(&range.start, range.end.as_deref())?);
    }
    let rows = rows.saturating_mul(step as u64);
    let ids_cost = (ranges.len() as u64).saturating_mul(ID_COST);
    let mut access = Access { column, ranges, direction: Direction::Forward, count: Count::No };
    let mut other = best.cost;
    let mut read = rows;
    if let Some(limit) = limit {
        // Now it is known how many rows a scan reads to find `limit` matches.
        let all = u128::from(planner.snapshot.count(source)?);
        let scan = all * u128::from(limit) / u128::from(rows.max(1));
        other = other.min(u64::try_from(scan).unwrap_or(u64::MAX));
        read = read.min(limit);
    }
    let cost = price(source, filters, stages, &mut access, &covers, read).saturating_add(ids_cost);
    if cost >= other {
        return Ok(None);
    }
    let from = Some(describe(target, &path, !rest.is_empty()));
    Ok(Some(Candidate { access, covers, cost, from }))
}

/// Changes a filter that reads only the link `column` to a filter on the linked record. It
/// returns `None` for a calculation: that can fail for a record that no other record links to.
fn on_target(filter: &Expr, column: usize, target: &mut Option<usize>) -> Option<Expr> {
    fn change(expr: &Expr, column: usize, target: &mut Option<usize>) -> Option<Expr> {
        let mut inner = |e: &Expr| change(e, column, target).map(Box::new);
        Some(match expr {
            Expr::Const(value) => Expr::Const(value.clone()),
            Expr::Column(c, hops) if *c == column => match hops.split_first() {
                // The link itself is the id of the linked record.
                None => Expr::Column(0, Vec::new()),
                Some((first, rest)) => {
                    *target = Some(first.tree);
                    Expr::Column(first.field + 1, rest.to_vec())
                }
            },
            Expr::Not(e) => Expr::Not(inner(e)?),
            Expr::In(e, values) => Expr::In(inner(e)?, values.clone()),
            Expr::Call(func, e) => Expr::Call(*func, inner(e)?),
            Expr::Binary(op, l, r) if !is_calculation(*op) => {
                Expr::Binary(*op, inner(l)?, inner(r)?)
            }
            Expr::Column(..)
            | Expr::Negate(_)
            | Expr::Binary(..)
            | Expr::Move(..)
            // A text that is too long is an error.
            | Expr::Matches(..)
            | Expr::Has(_)
            | Expr::InZone(..)
            | Expr::OrHidden(_) => return None,
        })
    }
    let mut found = None;
    let changed = change(filter, column, &mut found)?;
    // A filter on the link alone is a range of the index already.
    *target = Some(found?);
    Some(changed)
}

pub(super) fn is_calculation(op: BinaryOp) -> bool {
    matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div)
}
