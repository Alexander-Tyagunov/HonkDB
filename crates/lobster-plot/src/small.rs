//! Leaves small groups out of a plot that other people see.
//!
//! A number of one or two records tells about these records. So a number stands for at least
//! [`LEAST`] records here. The rules look at the records that have a value, because the sum of ten
//! records with one value is this value.

use lobster_core::{InputError, Value};

use crate::digits::Digits;
use crate::grid::{Line, named, total};
use crate::{Amount, Group, GroupKind, Result, Shape};

/// The fewest records of a number.
pub const LEAST: u64 = 5;
/// The digits that [`Shape::round`] keeps.
const DIGITS: u32 = 2;

/// Where the groups of a plot go. A group that is in neither list is not in the plot.
pub(crate) struct Parts {
    /// The largest one comes first, when the groups have a sum.
    pub kept: Vec<usize>,
    /// The groups that become one.
    pub other: Vec<usize>,
}

/// What is behind a group of a plot that other people see.
#[derive(Clone, Copy)]
pub(crate) struct Behind {
    pub records: u64,
    /// Nobody confirmed the name of the group, see [`crate::shape_of_known_groups`].
    pub is_new: bool,
}

/// Selects at most `max` groups, with the one for the others. With `behind`, no small and no new
/// group is in the plot by itself.
///
/// Only sums have others. They are at least two groups and [`LEAST`] records, or a reader could find
/// the number of the one small group in them.
pub(crate) fn parts(
    totals: &[Amount],
    behind: Option<&[Behind]>,
    max: usize,
    is_sum: bool,
) -> Parts {
    let is_hidden =
        |i: &usize| behind.is_some_and(|behind| behind[*i].records < LEAST || behind[*i].is_new);
    let (mut other, mut kept): (Vec<usize>, Vec<usize>) = (0..totals.len()).partition(is_hidden);
    if !is_sum {
        return Parts { kept, other: Vec::new() };
    }
    kept.sort_by(|a, b| totals[*b].compare(totals[*a]));
    let room = if other.is_empty() { max } else { max - 1 };
    if kept.len() > room {
        other.extend(kept.drain(max - 1..));
    }
    if let Some(behind) = behind {
        while !other.is_empty() && !is_safe(&other, behind) {
            match kept.pop() {
                Some(next) => other.push(next),
                None => other.clear(),
            }
        }
    }
    Parts { kept, other }
}

fn is_safe(other: &[usize], behind: &[Behind]) -> bool {
    other.len() > 1 && other.iter().map(|i| behind[*i].records).sum::<u64>() >= LEAST
}

/// Puts the small and the new groups of names into one, or removes them when they have no sum. The others keep
/// their order.
pub(crate) fn merge(lines: Vec<Line>, is_sum: bool) -> Result<Vec<Line>> {
    let behind: Vec<Behind> = lines.iter().map(Line::behind).collect();
    let mut totals = Vec::with_capacity(lines.len());
    for line in &lines {
        totals.push(line.total()?.unwrap_or(Amount::ZERO));
    }
    let Parts { kept, other } = parts(&totals, Some(&behind), usize::MAX, is_sum);
    let mut is_other = vec![None; lines.len()];
    for i in kept {
        is_other[i] = Some(false);
    }
    for i in &other {
        is_other[*i] = Some(true);
    }
    let kind = GroupKind::Other { groups: other.len() };
    let mut rest: Option<Line> = None;
    let mut all = Vec::with_capacity(lines.len());
    for (line, is_other) in lines.into_iter().zip(is_other) {
        match (is_other, &mut rest) {
            (None, _) => {}
            (Some(false), _) => all.push(line),
            (Some(true), None) => {
                let group = Group::new(String::new(), kind);
                rest = Some(Line { group, ..line });
            }
            (Some(true), Some(rest)) => {
                for (sum, value) in rest.values.iter_mut().zip(line.values) {
                    *sum = total([*sum, value].into_iter())?;
                }
                for (sum, count) in rest.counts.iter_mut().zip(line.counts) {
                    *sum += count;
                }
            }
        }
    }
    all.extend(rest);
    let labels = named(all.iter().map(|line| line.group.clone()).collect());
    for (line, group) in all.iter_mut().zip(labels) {
        line.group = group;
    }
    Ok(all)
}

/// Makes a gap from each number of too few records, and also from one of no records: a zero next to
/// a gap would tell which of them has some. A line that has only gaps goes away.
pub(crate) fn hide(lines: &mut Vec<Line>) {
    for line in lines.iter_mut() {
        for (value, count) in line.values.iter_mut().zip(&line.counts) {
            *value = value.filter(|_| *count >= LEAST);
        }
    }
    lines.retain(|line| line.values.iter().any(Option::is_some));
}

/// The rows of an answer without their last column, which has the numbers of records.
pub(crate) type Counted = (Vec<Vec<Value<'static>>>, Vec<u64>);

pub(crate) fn split_counts(rows: &[Vec<Value<'static>>]) -> Result<Counted> {
    let split = |row: &Vec<Value<'static>>| match row.split_last() {
        Some((Value::Int(count), rest)) => Some((rest.to_vec(), u64::try_from(*count).ok()?)),
        _ => None,
    };
    let all: Option<Vec<_>> = rows.iter().map(split).collect();
    let all = all.ok_or_else(|| InputError::new("the answer has no numbers of records"))?;
    Ok(all.into_iter().unzip())
}

impl Shape {
    /// Rounds all numbers to two digits, and numbers of records also to a multiple of 5. Then one
    /// more record rarely changes a number, and the change does not tell its value.
    pub fn round(&mut self, is_count: bool) {
        let (step, digits) =
            if is_count { (LEAST, Digits::TwoOfRecords) } else { (0, Digits::Two) };
        self.digits = digits;
        self.each(|value| value.rounded(DIGITS, step));
    }

    /// Keeps only the digits that the picture shows, so that no other part of an answer has more.
    pub fn keep_shown_digits(&mut self) {
        self.digits = Digits::Shown;
        self.each(Amount::shown);
    }

    fn each(&mut self, change: impl Fn(Amount) -> Amount) {
        let round = |value: &mut Amount| *value = change(*value);
        for series in &mut self.series {
            series.values.iter_mut().flatten().for_each(round);
        }
        self.without_x.iter_mut().flatten().for_each(round);
        for (x, y) in &mut self.points {
            round(x);
            round(y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behind(counts: &[u64]) -> Vec<Behind> {
        counts.iter().map(|records| Behind { records: *records, is_new: false }).collect()
    }

    fn select(counts: &[u64], max: usize) -> (Vec<usize>, Vec<usize>) {
        select_of(&behind(counts), max)
    }

    fn select_of(behind: &[Behind], max: usize) -> (Vec<usize>, Vec<usize>) {
        let totals: Vec<Amount> =
            behind.iter().map(|group| Amount::from_count(group.records)).collect();
        let Parts { kept, mut other } = parts(&totals, Some(behind), max, true);
        other.sort_unstable();
        (kept, other)
    }

    #[test]
    fn others_never_have_one_small_group_or_too_few_records() {
        assert_eq!(select(&[9, 5, 7], 9), (vec![0, 2, 1], vec![]));
        assert_eq!(select(&[9, 3, 7, 2], 9), (vec![0, 2], vec![1, 3]));
        // One small group takes the next one, also when it would have enough records without it.
        assert_eq!(select(&[9, 4, 7], 9), (vec![0], vec![1, 2]));
        // Two small groups with four records are still too few.
        assert_eq!(select(&[9, 3, 1], 9), (vec![], vec![0, 1, 2]));
        assert_eq!(select(&[3, 1], 9), (vec![], vec![]));
        assert_eq!(select(&[4], 9), (vec![], vec![]));
        assert_eq!(select(&[], 9), (vec![], vec![]));
    }

    #[test]
    fn the_limit_of_groups_has_a_place_for_the_others() {
        assert_eq!(select(&[9, 8, 7, 6], 3), (vec![0, 1], vec![2, 3]));
        assert_eq!(select(&[9, 8, 7, 1], 3), (vec![0, 1], vec![2, 3]));
        assert_eq!(select(&[9, 8, 7], 3), (vec![0, 1, 2], vec![]));
    }

    #[test]
    fn a_new_group_is_with_the_others_also_when_it_is_large() {
        let mut groups = behind(&[9, 100, 7, 80]);
        groups[1].is_new = true;
        // The only new group takes the smallest known one, or its number would be there.
        assert_eq!(select_of(&groups, 9), (vec![3, 0], vec![1, 2]));
        groups[3].is_new = true;
        assert_eq!(select_of(&groups, 9), (vec![0, 2], vec![1, 3]));
    }

    #[test]
    fn groups_without_a_sum_have_no_others() {
        let Parts { kept, other } = parts(&[Amount::ZERO; 3], Some(&behind(&[5, 4, 6])), 9, false);
        assert_eq!((kept, other), (vec![0, 2], vec![]));
    }

    #[test]
    fn a_round_number_has_two_digits() {
        let round = |value: f64, step| {
            Amount::from_f64(value).map(|value| value.rounded(DIGITS, step).to_f64())
        };
        assert_eq!(round(1_284.0, 0), Some(1_300.0));
        assert_eq!(round(-0.0, 0), Some(0.0));
        for (count, rounded) in [(0, 0), (6, 5), (17, 15), (18, 20), (98, 100), (1_249, 1_200)] {
            assert_eq!(
                Amount::from_count(count).rounded(DIGITS, LEAST),
                Amount::from_count(rounded)
            );
        }
    }
}
