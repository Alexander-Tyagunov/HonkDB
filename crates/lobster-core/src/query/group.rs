//! Groups and their totals.

use std::collections::HashMap;

use super::ast::BinaryOp;
use super::bind::{Agg, AggFunc};
use super::budget::Budget;
use super::exec::{Values, size, size_of_row};
use super::expr::{Expr, Links, Row, binary, overflow};
use crate::{Decimal, Result, Value, keys};

/// With no more groups than this, a look at each one costs less than a hash.
const SEARCH_ALL: usize = 8;

/// The most stored bytes to remember for a group.
const MAX_KNOWN: usize = 64;

/// The most links to remember with their group.
const MAX_LINKED: usize = 1 << 16;

/// The groups of an aggregate, in the order of their first rows.
pub(super) struct Groups<'q> {
    keys: &'q [Expr],
    aggs: &'q [Agg],
    list: Vec<Group>,
    /// The totals of all groups, one group after the other. One list is faster than one for each group.
    states: Vec<AggState>,
    /// The position of each group, when there are more than `SEARCH_ALL`.
    positions: HashMap<Vec<u8>, usize>,
    /// The key of the current row. It stays here, so that a row needs no new memory.
    key: Vec<u8>,
    /// The column, when the only key is a column of the record.
    column: Option<usize>,
    /// For stored bytes of this column: their group. It makes the first groups fast to find.
    known: Vec<(Vec<u8>, usize)>,
    /// The position of each group with an int as its only key, such as a link.
    ints: HashMap<i64, usize>,
    /// The link, when the only key is a field of a linked record: `group customer.country`.
    link: Option<usize>,
    /// The group of each id in this link. Thus each linked record is read one time.
    linked: HashMap<i64, usize>,
}

struct Group {
    key: Vec<u8>,
    values: Values,
}

impl<'q> Groups<'q> {
    pub(super) fn new(keys: &'q [Expr], aggs: &'q [Agg]) -> Self {
        let (column, link) = match keys {
            [Expr::Column(column, hops)] if hops.is_empty() => (Some(*column), None),
            [Expr::Column(column, _)] => (None, Some(*column)),
            _ => (None, None),
        };
        let mut groups = Self {
            keys,
            aggs,
            list: Vec::new(),
            positions: HashMap::new(),
            key: Vec::new(),
            column,
            known: Vec::new(),
            states: Vec::new(),
            ints: HashMap::new(),
            link,
            linked: HashMap::new(),
        };
        if keys.is_empty() {
            // Without keys there is always one result row.
            groups.insert(Vec::new());
        }
        groups
    }

    /// Adds a group with the current key.
    fn insert(&mut self, values: Values) {
        let state = |agg: &Agg| AggState { func: agg.func, count: 0, value: Value::Null };
        self.states.extend(self.aggs.iter().map(state));
        self.list.push(Group { key: self.key.clone(), values });
        if self.list.len() > SEARCH_ALL {
            // The first time, all groups are missing.
            let known = self.positions.len();
            for (i, group) in self.list.iter().enumerate().skip(known) {
                self.positions.insert(group.key.clone(), i);
            }
        }
    }

    /// Finds the group with the current key.
    fn position(&self) -> Option<usize> {
        if self.list.len() > SEARCH_ALL {
            return self.positions.get(&self.key).copied();
        }
        self.list.iter().position(|group| group.key == self.key)
    }

    /// Finds the group of a row, or adds it.
    fn find(&mut self, row: &impl Row, links: &Links<'_>, budget: &mut Budget) -> Result<usize> {
        let Some(link) = self.link else { return self.find_by_key(row, links, budget) };
        let Value::Int(id) = row.column(link)? else {
            return self.find_by_key(row, links, budget);
        };
        if let Some(i) = self.linked.get(&id) {
            return Ok(*i);
        }
        let i = self.find_by_key(row, links, budget)?;
        if self.linked.len() < MAX_LINKED {
            budget.take(size_of::<(i64, usize)>())?;
            self.linked.insert(id, i);
        }
        Ok(i)
    }

    fn find_by_key(
        &mut self,
        row: &impl Row,
        links: &Links<'_>,
        budget: &mut Budget,
    ) -> Result<usize> {
        let stored = self.column.and_then(|column| row.stored(column));
        if let Some(stored) = stored
            && let Some((_, i)) = self.known.iter().find(|(bytes, _)| is_same(bytes, stored))
        {
            return Ok(*i);
        }
        self.key.clear();
        let mut int = None;
        for expr in self.keys {
            let value = expr.eval(row, links)?;
            if let (Value::Int(v), 1) = (&value, self.keys.len()) {
                if let Some(i) = self.ints.get(v) {
                    return Ok(*i);
                }
                int = Some(*v);
            }
            keys::encode(&value, &mut self.key);
        }
        let i = match self.position() {
            Some(i) => i,
            None => {
                let values = self.keys.iter().map(|e| e.eval(row, links).map(Value::into_owned));
                let values = values.collect::<Result<Values>>()?;
                let states = self.aggs.len() * size_of::<AggState>();
                // The list and the positions each have the key.
                let position =
                    self.key.len() + size_of::<(Vec<u8>, usize)>() + size_of::<(i64, usize)>();
                budget.take(size_of_row(&self.key, &values) + states + position)?;
                self.insert(values);
                self.list.len() - 1
            }
        };
        if let Some(int) = int {
            self.ints.insert(int, i);
        }
        // With many groups, a look at the stored bytes would only cost time.
        if self.list.len() > SEARCH_ALL {
            self.column = None;
            self.known = Vec::new();
        } else if let Some(stored) = stored.filter(|bytes| bytes.len() <= MAX_KNOWN)
            && self.known.len() < SEARCH_ALL
        {
            self.known.push((stored.to_vec(), i));
        }
        Ok(i)
    }

    /// Adds a row to its group.
    pub(super) fn add(
        &mut self,
        row: &impl Row,
        links: &Links<'_>,
        budget: &mut Budget,
    ) -> Result<()> {
        let i = self.find(row, links, budget)?;
        let first = i * self.aggs.len();
        for (agg, state) in self.aggs.iter().zip(&mut self.states[first..]) {
            match &agg.arg {
                Some(expr) => state.add(&expr.eval(row, links)?, budget)?,
                None => state.count += 1,
            }
        }
        Ok(())
    }

    /// Gives the result rows in key order, each with the memory that it gives back.
    pub(super) fn finish(&mut self) -> impl Iterator<Item = Result<(usize, Values)>> + use<> {
        self.positions = HashMap::new();
        self.ints = HashMap::new();
        self.linked = HashMap::new();
        let list = std::mem::take(&mut self.list);
        let mut states = std::mem::take(&mut self.states).into_iter();
        let count = self.aggs.len();
        let mut groups: Vec<(Group, Vec<AggState>)> =
            list.into_iter().map(|group| (group, states.by_ref().take(count).collect())).collect();
        groups.sort_unstable_by(|a, b| a.0.key.cmp(&b.0.key));
        groups.into_iter().map(|(group, states)| {
            let size = size_of_row(&group.key, &group.values);
            let mut row = group.values;
            for state in states {
                row.push(state.finish()?);
            }
            Ok((size, row))
        })
    }
}

/// Compares two short lists of bytes. For a few bytes, this is faster than a call of `memcmp`.
fn is_same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b)
}

struct AggState {
    func: AggFunc,
    /// The number of values that are not null.
    count: i64,
    /// The sum, the lowest value or the highest value.
    value: Value<'static>,
}

impl AggState {
    fn add(&mut self, value: &Value<'_>, budget: &mut Budget) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        self.count += 1;
        let replace = match self.func {
            AggFunc::Count => return Ok(()),
            AggFunc::Sum | AggFunc::Avg => match (&mut self.value, value) {
                (Value::Null, _) => true,
                // The usual types change in their place.
                (Value::Int(sum), Value::Int(v)) => {
                    *sum = sum.checked_add(*v).ok_or_else(overflow)?;
                    return Ok(());
                }
                (Value::Decimal(sum), Value::Decimal(v)) => {
                    *sum = sum.checked_add(*v).ok_or_else(overflow)?;
                    return Ok(());
                }
                (sum, _) => {
                    *sum = binary(BinaryOp::Add, sum, value)?;
                    return Ok(());
                }
            },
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
                Ok(avg.map(Value::Decimal).ok_or_else(overflow)?)
            }
            (AggFunc::Avg, sum) => binary(BinaryOp::Div, &sum, &Value::Int(self.count)),
            (_, value) => Ok(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::QueryOptions;

    /// The change from a search of all groups to the hash table must not lose or repeat a group.
    #[test]
    fn each_number_of_groups_gives_correct_totals() {
        let keys = [Expr::Column(0, Vec::new())];
        let arg = Some(Expr::Column(1, Vec::new()));
        let aggs = [Agg { func: AggFunc::Sum, arg }, Agg { func: AggFunc::Count, arg: None }];
        let links = Links::new(Vec::new(), Vec::new(), crate::Zone::UTC);
        for n in [1, 7, 8, 9, 10, 100] {
            let mut budget = Budget::new(&QueryOptions::default());
            let mut groups = Groups::new(&keys, &aggs);
            for i in 0..n * 3 {
                let row = vec![Value::Int(-(i % n)), Value::Int(i)];
                groups.add(&row, &links, &mut budget).unwrap();
            }
            let rows: Vec<Values> = groups.finish().map(|row| row.unwrap().1).collect();
            let wanted = |k: i64| [-k, 3 * k + 3 * n, 3].map(Value::Int).to_vec();
            assert_eq!(rows, (0..n).rev().map(wanted).collect::<Vec<_>>());
        }
    }
}
