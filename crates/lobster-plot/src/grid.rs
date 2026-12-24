//! Puts the rows of an answer into series: groups along the x axis, and a few series.

use std::collections::{HashMap, HashSet};

use lobster_core::{InputError, Value};

use crate::linked::Names;
use crate::name::with_end;
use crate::{Amount, Bucket, MAX_SERIES, Result};

/// A group of records, for example a month or a country.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The text for a person. No two groups of a plot have the same one.
    pub label: String,
    /// What the group is, because a real group can have the name `Other` or `Empty` too.
    pub kind: GroupKind,
    /// The number, when the field is a number.
    pub number: Option<Amount>,
    /// The first or the last group of dates has only a part of its days. Its label says so too.
    pub is_part: bool,
}

/// The end of the label of a group with a part of its days.
const PART: &str = " (a part)";

impl Group {
    pub(crate) fn new(label: String, kind: GroupKind) -> Self {
        Self { label, kind, number: None, is_part: false }
    }

    /// Says that the group has only a part of its days, or its number looks like a fall.
    pub(crate) fn mark_part(&mut self) {
        self.is_part = true;
        self.label = with_end(&self.label, PART);
    }

    /// The label without the words of [`Group::mark_part`].
    pub(crate) fn plain_label(&self) -> &str {
        let label = self.label.strip_suffix(PART).filter(|_| self.is_part);
        label.unwrap_or(&self.label)
    }
}

/// What a group has in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// The records with one value.
    Value,
    /// The records without a value.
    Empty,
    /// All smaller groups together. Their names are not in the plot.
    Other {
        /// The number of these groups.
        groups: usize,
    },
}

/// Numbers of one color, with one number for each group along the x axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// The group of the split field. A plot without a split has one series without it.
    pub group: Option<Group>,
    /// `None` is a gap: there is no average, lowest or highest value.
    pub values: Vec<Option<Amount>>,
}

/// One place on the x axis.
pub(crate) struct Line {
    pub group: Group,
    /// The place of a date, see [`Bucket::place`].
    pub place: Option<i64>,
    /// One for each series.
    pub values: Vec<Option<Amount>>,
}

impl Line {
    pub(crate) fn total(&self) -> Result<Option<Amount>> {
        total(self.values.iter().copied())
    }
}

/// The rows of an answer as lines.
pub(crate) struct Grid {
    pub series: Vec<Option<Group>>,
    pub lines: Vec<Line>,
}

/// The groups of one column. The text of two different values of one type is different.
#[derive(Default)]
struct Groups<'a> {
    /// With names, the group is a link, and its name is in the column before it.
    names: Option<&'a Names>,
    positions: HashMap<Option<String>, usize>,
    list: Vec<Group>,
}

impl<'a> Groups<'a> {
    fn new(names: Option<&'a Names>) -> Self {
        Self { names, ..Self::default() }
    }

    /// Takes the group from the start of a row. Returns its position and its value.
    fn take<'r>(&mut self, row: &mut &'r [Value<'static>]) -> Result<(usize, &'r Value<'static>)> {
        let all: &'r [Value<'static>] = row;
        let (name, value, rest) = match all {
            [name, value, rest @ ..] if self.names.is_some() => (Some(name), value, rest),
            [value, rest @ ..] if self.names.is_none() => (None, value, rest),
            _ => return Err(other_columns()),
        };
        *row = rest;
        Ok((self.position(value, name)?, value))
    }

    fn position(&mut self, value: &Value<'_>, name: Option<&Value<'_>>) -> Result<usize> {
        let text = (!value.is_null()).then(|| value.to_string());
        if let Some(position) = self.positions.get(&text) {
            return Ok(*position);
        }
        let is_number = matches!(value, Value::Int(_) | Value::Decimal(_) | Value::Float(_));
        let kind = if text.is_some() { GroupKind::Value } else { GroupKind::Empty };
        let label = match (&text, self.names) {
            (Some(id), Some(names)) => {
                let name = name.filter(|name| !name.is_null()).map(ToString::to_string);
                let name = name.filter(|name| !name.is_empty());
                name.unwrap_or_else(|| Names::unnamed(&names.target, id))
            }
            _ => text.clone().unwrap_or_default(),
        };
        self.list.push(Group {
            label,
            kind,
            number: if is_number { Amount::read(value)? } else { None },
            is_part: false,
        });
        self.positions.insert(text, self.list.len() - 1);
        Ok(self.list.len() - 1)
    }
}

fn other_columns() -> InputError {
    InputError::new("the answer has other columns than the plot")
}

impl Grid {
    /// Reads rows of a group, a second group with `has_split`, and a number. `names` says which of the
    /// two groups are links with a name.
    pub(crate) fn read(
        rows: &[Vec<Value<'static>>],
        [x_names, split_names]: &[Option<Names>; 2],
        bucket: Option<Bucket>,
        has_split: bool,
        is_sum: bool,
    ) -> Result<Self> {
        let mut xs = Groups::new(x_names.as_ref());
        let mut splits = Groups::new(split_names.as_ref());
        let mut cells = Vec::with_capacity(rows.len());
        let mut places = Vec::new();
        for row in rows {
            let mut rest = row.as_slice();
            let (at, x) = xs.take(&mut rest)?;
            let split = if has_split { splits.take(&mut rest)?.0 } else { 0 };
            let [value] = rest else { return Err(other_columns()) };
            if at == places.len() {
                places.push(match bucket {
                    Some(bucket) if !x.is_null() => Some(bucket.place(x).ok_or_else(|| {
                        InputError::new("the answer has a group that is not a date")
                    })?),
                    _ => None,
                });
            }
            cells.push((at, split, Amount::read(value)?));
        }
        let (series, position) = if has_split {
            let mut totals = vec![Amount::ZERO; splits.list.len()];
            for (_, split, value) in &cells {
                totals[*split] = totals[*split].plus(value.unwrap_or(Amount::ZERO))?;
            }
            let (groups, position) = fold(splits.list, &totals, MAX_SERIES, is_sum)?;
            (groups.into_iter().map(Some).collect(), position)
        } else {
            (vec![None], vec![0])
        };
        // A group without records has the sum 0, but it has no average.
        let missing = is_sum.then_some(Amount::ZERO);
        let mut lines: Vec<Line> = named(xs.list)
            .into_iter()
            .zip(places)
            .map(|(group, place)| {
                // A year is a date here and not a number.
                let number = group.number.filter(|_| bucket.is_none());
                let group = Group { number, ..group };
                Line { group, place, values: vec![missing; series.len()] }
            })
            .collect();
        for (at, split, value) in cells {
            let cell = &mut lines[at].values[position[split]];
            *cell = match (*cell, value) {
                (Some(sum), Some(value)) if is_sum => Some(sum.plus(value)?),
                (cell, None) => cell,
                (None, value) => value,
                (Some(_), Some(_)) => {
                    return Err(InputError::new("the answer has the same group two times"));
                }
            };
        }
        Ok(Self { series, lines })
    }
}

/// Keeps the largest groups and puts the rest into one, so there are at most `max`. It returns
/// the groups and the new position of each earlier one.
pub(crate) fn fold(
    groups: Vec<Group>,
    totals: &[Amount],
    max: usize,
    is_sum: bool,
) -> Result<(Vec<Group>, Vec<usize>)> {
    let count = groups.len();
    if !is_sum {
        if count > max {
            return Err(InputError::new(format!("there are {count} series, and {max} fit"))
                .hint("an average, a lowest or a highest value has no rest: filter the records"));
        }
        return Ok((named(groups), (0..count).collect()));
    }
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|a, b| totals[*b].compare(totals[*a]));
    let kept = if count > max { max - 1 } else { count };
    let mut position = vec![kept; count];
    for (new, old) in order[..kept].iter().enumerate() {
        position[*old] = new;
    }
    let mut kept_groups: Vec<(usize, Group)> =
        position.iter().copied().zip(groups).filter(|(position, _)| *position < kept).collect();
    kept_groups.sort_by_key(|(position, _)| *position);
    let mut groups: Vec<Group> = kept_groups.into_iter().map(|(_, group)| group).collect();
    if count > kept {
        let kind = GroupKind::Other { groups: count - kept };
        groups.push(Group::new(String::new(), kind));
    }
    Ok((named(groups), position))
}

/// Gives a label to the groups that have no text of their own.
fn named(mut groups: Vec<Group>) -> Vec<Group> {
    let mut taken: HashSet<String> = HashSet::new();
    let is_real = |group: &Group| group.kind == GroupKind::Value && !group.label.is_empty();
    taken.extend(groups.iter().filter(|group| is_real(group)).map(|group| group.label.clone()));
    for group in groups.iter_mut().filter(|group| !is_real(group)) {
        let mut label = match group.kind {
            GroupKind::Value => "Empty text".to_owned(),
            GroupKind::Empty => "Empty".to_owned(),
            GroupKind::Other { groups } => format!("Other ({groups} groups)"),
        };
        // Each turn needs one more real group with such a name, so it ends.
        while !taken.insert(label.clone()) {
            label.push('*');
        }
        group.label = label;
    }
    groups
}

/// The sum of the numbers that are there.
pub(crate) fn total(values: impl Iterator<Item = Option<Amount>>) -> Result<Option<Amount>> {
    let mut sum: Option<Amount> = None;
    for value in values.flatten() {
        sum = Some(sum.map_or(Ok(value), |sum| sum.plus(value))?);
    }
    Ok(sum)
}
