//! The group of each number, such as the id of a link.

use std::collections::HashMap;

use super::budget::Budget;
use crate::Result;

/// Numbers from 0 up to this have a place in a list. The list takes at most 4 MiB.
const MAX_LISTED: usize = 1 << 20;
const NONE: u32 = u32::MAX;

/// Ids count from 1, so a list finds the group of an id in one step. Other numbers use a hash
/// table, which somebody who selects the numbers cannot make slow.
#[derive(Default)]
pub(super) struct Positions {
    list: Vec<u32>,
    others: HashMap<i64, usize>,
    len: usize,
}

impl Positions {
    pub(super) fn get(&self, number: i64) -> Option<usize> {
        if let Some(i) = usize::try_from(number).ok().and_then(|at| self.list.get(at))
            && *i != NONE
        {
            return Some(*i as usize);
        }
        if self.others.is_empty() { None } else { self.others.get(&number).copied() }
    }

    pub(super) fn insert(&mut self, number: i64, i: usize, budget: &mut Budget) -> Result<()> {
        self.len += 1;
        let at = usize::try_from(number).ok().filter(|at| *at < self.room());
        let (Some(at), Ok(short)) = (at, u32::try_from(i)) else {
            budget.take(size_of::<(i64, usize)>())?;
            self.others.insert(number, i);
            return Ok(());
        };
        if at >= self.list.len() {
            let len = (at + 1).next_power_of_two();
            budget.take((len - self.list.len()) * size_of::<u32>())?;
            self.list.resize(len, NONE);
        }
        self.list[at] = short;
        Ok(())
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The numbers that can be in the list. A few groups with high numbers get no long list.
    fn room(&self) -> usize {
        self.len.saturating_mul(64).clamp(1024, MAX_LISTED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::QueryOptions;

    #[test]
    fn each_number_has_its_own_position() {
        let mut budget = Budget::new(&QueryOptions::default());
        let mut positions = Positions::default();
        let high = MAX_LISTED as i64;
        // 5000 goes to the table first. Later, the list has room for it.
        let numbers = [5000, 0, 1, -1, i64::MIN, i64::MAX, high - 1, high, 1023, 1024];
        for (i, number) in numbers.into_iter().chain(2000..4999).enumerate() {
            assert_eq!(positions.get(number), None);
            positions.insert(number, i, &mut budget).unwrap();
        }
        for (i, number) in numbers.into_iter().chain(2000..4999).enumerate() {
            assert_eq!(positions.get(number), Some(i), "{number}");
        }
        assert_eq!(positions.get(4999), None);
        assert!(positions.list.len() <= MAX_LISTED);
    }
}
