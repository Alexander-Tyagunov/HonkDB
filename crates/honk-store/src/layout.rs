//! The three layouts of tree pages, and the counts that two of them have.

use std::ops::{Add, AddAssign, Sub};

/// What the cells of a tree page have. All pages of a tree have the same layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Layout {
    /// Format 1: a branch has only its children.
    Plain = 0,
    /// A branch also has the number of keys below each child.
    Counted = 1,
    /// All keys are a value and an 8-byte id. A leaf cell has one value and a list of its ids, and
    /// a branch also has the number of values below each child.
    Compact = 2,
}

impl Layout {
    pub(crate) fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Plain),
            1 => Some(Self::Counted),
            2 => Some(Self::Compact),
            _ => None,
        }
    }

    /// The bytes of a branch cell before its key: key length, child and counts.
    pub(crate) const fn branch_header(self) -> usize {
        match self {
            Self::Plain => 10,
            Self::Counted => 16,
            Self::Compact => 22,
        }
    }
}

/// How many keys and different values a part of a tree has, or how many a change adds.
///
/// A page stores each number in 48 bits, so the sum of a page always fits.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Sum {
    pub(crate) keys: i64,
    /// Only the compact layout has this number. In the others it is 0.
    pub(crate) values: i64,
}

impl Sum {
    pub(crate) const ONE_KEY: Self = Self { keys: 1, values: 0 };

    pub(crate) fn is_valid(self) -> bool {
        self.keys >= 0 && self.values >= 0
    }
}

impl Add for Sum {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self { keys: self.keys + other.keys, values: self.values + other.values }
    }
}

impl AddAssign for Sum {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Sum {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self { keys: self.keys - other.keys, values: self.values - other.values }
    }
}
