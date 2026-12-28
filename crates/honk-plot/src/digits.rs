//! What a reader must know about the digits of the numbers in a file or on a page.

use crate::{Axis, Group, GroupKind, Kind, Shape, cloud, scale};

const THREE: &str = "Numbers from 10,000 are rounded to three digits.";
const TWO: &str = "The values are rounded to two digits.";
const TWO_OF_RECORDS: &str =
    "The numbers of records are rounded to two digits and to a multiple of 5.";
/// [`Shape::round`] does not change the numbers along the x axis.
const OTHERS: &str = " Other numbers from 10,000 are rounded to three digits.";

/// From here on, [`scale::rounded`] keeps three digits.
const LONG: f64 = 1e4;

/// How many digits the numbers of a [`Shape`] have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Digits {
    All,
    /// Those that the picture shows. A frame has no others.
    Shown,
    Two,
    TwoOfRecords,
}

/// Where a reader sees the numbers of a [`Shape`]. The records without a place on the x axis are
/// not everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// A picture and its table, with all numbers.
    Table,
    /// Only the picture. It has a number for those records when there is one series.
    Picture,
    /// Blocks, without those records.
    Blocks,
}

impl Shape {
    /// The rule for its numbers in a file or on a page of other people.
    pub fn rounding_rule(&self) -> String {
        self.rule(self.places().next().is_some())
    }

    /// The same rule, or `None` when no number is so long that it matters.
    ///
    /// It looks only at the numbers that a reader sees. A sentence that is there only after a real
    /// change would tell which numbers are exact.
    pub fn rounding(&self, seen: Seen) -> Option<String> {
        let has_long_place = self.places().any(is_long);
        let is_there = match self.digits {
            // The picture of one number has all its digits.
            Digits::All if self.kind == Kind::Number => false,
            Digits::All | Digits::Shown => has_long_place || self.values(seen).any(is_long),
            Digits::Two | Digits::TwoOfRecords => true,
        };
        is_there.then(|| self.rule(has_long_place))
    }

    fn rule(&self, has_others: bool) -> String {
        let values = match self.digits {
            Digits::All | Digits::Shown => return THREE.to_owned(),
            Digits::Two => TWO,
            Digits::TwoOfRecords => TWO_OF_RECORDS,
        };
        format!("{values}{}", if has_others { OTHERS } else { "" })
    }

    /// The rounded numbers along the x axis. A bar has all digits of its number, as a name.
    fn places(&self) -> impl Iterator<Item = f64> {
        let is_place =
            |group: &&Group| self.axis == Axis::Numbers && group.kind == GroupKind::Value;
        self.groups.iter().filter(is_place).filter_map(|group| Some(group.number?.to_f64()))
    }

    fn values(&self, seen: Seen) -> impl Iterator<Item = f64> {
        let without_x = match seen {
            Seen::Table => self.without_x.as_slice(),
            Seen::Picture if self.without_x.len() == 1 => self.without_x.as_slice(),
            Seen::Picture | Seen::Blocks => &[],
        };
        let series = self.series.iter().flat_map(|series| series.values.iter().flatten());
        let points = self.points.iter().flat_map(|(x, y)| [x, y]);
        series.chain(without_x.iter().flatten()).chain(points).map(|amount| amount.to_f64())
    }
}

impl cloud::Picture {
    /// The rule for the numbers of its records.
    pub fn rounding_rule(&self) -> String {
        THREE.to_owned()
    }

    /// As [`Shape::rounding`].
    pub fn rounding(&self) -> Option<String> {
        self.numbers().any(is_long).then(|| THREE.to_owned())
    }
}

fn is_long(value: f64) -> bool {
    scale::rounded(value).abs() >= LONG
}
