//! The settings of a plot.

use crate::Bucket;

/// What a plot shows. [`crate::check()`] says whether the parts fit together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plot {
    /// Where the rows come from.
    pub source: Source,
    /// How it looks.
    pub kind: Kind,
    /// The field of the x axis, the slices or the steps, for example `customer.country`.
    pub x: Option<String>,
    /// The size of the groups when `x` is a date or a time.
    pub bucket: Option<Bucket>,
    /// The field that makes more than one series. In a heatmap, it makes the lines.
    pub split: Option<String>,
    /// The number of each group.
    pub measure: Measure,
    /// The order of bars.
    pub order: Order,
    /// The most bars, slices, columns of a heatmap or points.
    pub limit: Option<usize>,
}

impl Plot {
    /// A plot that counts records, without other settings.
    pub fn new(source: Source, kind: Kind) -> Self {
        Self {
            source,
            kind,
            x: None,
            bucket: None,
            split: None,
            measure: Measure::Count,
            order: Order::Natural,
            limit: None,
        }
    }
}

/// The rows behind a plot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// All records of a collection.
    Collection(String),
    /// The rows of a query, which the plot groups further. The caller has its parameters.
    Query(String),
}

/// The kind of a plot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One number.
    Number,
    /// Bars from zero.
    Bars(Bars),
    /// A line through the groups.
    Line,
    /// A filled line. With a split, the areas are on top of each other.
    Area,
    /// The running total.
    Progression,
    /// The parts of a total.
    Pie {
        /// Leaves the middle empty.
        donut: bool,
    },
    /// One point for each record.
    Scatter {
        /// The number on the y axis.
        y: String,
    },
    /// The number of records in steps of equal size.
    Histogram,
    /// Colors for two groups.
    Heatmap,
}

/// How bars with a split stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bars {
    /// Without a split.
    Plain,
    /// Next to each other.
    Grouped,
    /// On top of each other.
    Stacked,
    /// On top of each other, and each bar is 100%.
    Share,
}

/// The number of a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Measure {
    /// The number of records.
    Count,
    /// The sum of a field.
    Sum(String),
    /// The mean of a field.
    Avg(String),
    /// The lowest value of a field.
    Min(String),
    /// The highest value of a field.
    Max(String),
}

/// The order of bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// The order of the groups themselves, for example of the time.
    Natural,
    /// The highest value first.
    Largest,
    /// The lowest value first.
    Smallest,
}

impl Measure {
    /// The field, except for a count.
    pub fn field(&self) -> Option<&str> {
        match self {
            Self::Count => None,
            Self::Sum(field) | Self::Avg(field) | Self::Min(field) | Self::Max(field) => {
                Some(field)
            }
        }
    }

    /// Returns `true` when two groups together have the sum of their numbers.
    pub fn is_sum(&self) -> bool {
        matches!(self, Self::Count | Self::Sum(_))
    }

    /// The name for a person: `Sum of net total`.
    pub fn name(&self) -> String {
        let what = match self {
            Self::Count => return "Number of records".to_owned(),
            Self::Sum(_) => "Sum",
            Self::Avg(_) => "Average",
            Self::Min(_) => "Lowest",
            Self::Max(_) => "Highest",
        };
        format!("{what} of {}", in_words(self.field().unwrap_or_default()))
    }

    /// The text in a query: `sum(net_total)`.
    pub fn expression(&self) -> String {
        let function = match self {
            Self::Count => "count",
            Self::Sum(_) => "sum",
            Self::Avg(_) => "avg",
            Self::Min(_) => "min",
            Self::Max(_) => "max",
        };
        format!("{function}({})", self.field().unwrap_or_default())
    }
}

impl Kind {
    /// Returns `true` when the place along the x axis has a meaning, so a line can connect it.
    pub(crate) fn is_ordered(&self) -> bool {
        matches!(self, Self::Line | Self::Area | Self::Progression)
    }

    /// Returns `true` when the parts are on top of each other or in a circle.
    pub(crate) fn is_whole(&self, has_split: bool) -> bool {
        match self {
            Self::Bars(Bars::Stacked | Bars::Share) | Self::Pie { .. } => true,
            Self::Area => has_split,
            _ => false,
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Number => "a number",
            Self::Bars(Bars::Plain) => "a bar chart",
            Self::Bars(Bars::Grouped) => "a chart with grouped bars",
            Self::Bars(Bars::Stacked) => "a chart with stacked bars",
            Self::Bars(Bars::Share) => "a chart with shares",
            Self::Line => "a line",
            Self::Area => "an area",
            Self::Progression => "a progression",
            Self::Pie { .. } => "a pie",
            Self::Scatter { .. } => "a scatter plot",
            Self::Histogram => "a histogram",
            Self::Heatmap => "a heatmap",
        }
    }
}

/// The path of a field in words: `customer.full_name` becomes `customer full name`.
pub(crate) fn in_words(path: &str) -> String {
    path.replace(['.', '_'], " ")
}
