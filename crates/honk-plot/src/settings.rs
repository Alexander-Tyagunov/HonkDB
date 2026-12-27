//! The names of the settings of a plot in JSON. The web app, the frames and the desktop app use
//! the same ones.

use crate::cloud::Layout;
use crate::{Bars, Bucket, Kind, Measure, Order};

/// The kinds without a setting of their own.
pub const KINDS: [(&str, Kind); 12] = [
    ("number", Kind::Number),
    ("bars", Kind::Bars(Bars::Plain)),
    ("grouped", Kind::Bars(Bars::Grouped)),
    ("stacked", Kind::Bars(Bars::Stacked)),
    ("shares", Kind::Bars(Bars::Share)),
    ("line", Kind::Line),
    ("area", Kind::Area),
    ("progression", Kind::Progression),
    ("pie", Kind::Pie { donut: false }),
    ("donut", Kind::Pie { donut: true }),
    ("histogram", Kind::Histogram),
    ("heatmap", Kind::Heatmap),
];
/// A scatter plot, which also has the field of its y axis.
pub const POINTS: &str = "points";
/// The sizes of the groups of a date.
pub const BUCKETS: [(&str, Bucket); 5] = [
    ("day", Bucket::Day),
    ("week", Bucket::Week),
    ("month", Bucket::Month),
    ("quarter", Bucket::Quarter),
    ("year", Bucket::Year),
];
/// The orders of bars.
pub const ORDERS: [(&str, Order); 3] =
    [("natural", Order::Natural), ("largest", Order::Largest), ("smallest", Order::Smallest)];
/// The layouts of the 3D view of single records.
pub const LAYOUTS: [(&str, Layout); 4] = [
    ("space", Layout::Space),
    ("stacks", Layout::Stacks),
    ("plane", Layout::Flat),
    ("year", Layout::Ring),
];

/// Finds a value by its name.
pub fn find<T: Clone>(all: &[(&str, T)], name: &str) -> Option<T> {
    all.iter().find(|(own, _)| *own == name).map(|(_, value)| value.clone())
}

/// The name of a value. A value that is not in the list has an empty one.
pub fn name_of<T: PartialEq>(all: &[(&'static str, T)], value: &T) -> &'static str {
    all.iter().find(|(_, own)| own == value).map_or("", |(name, _)| *name)
}

/// The name of a kind, and the field of the y axis of a scatter plot.
pub fn kind_name(kind: &Kind) -> (&'static str, Option<&str>) {
    match kind {
        Kind::Scatter { y } => (POINTS, Some(y)),
        kind => (name_of(&KINDS, kind), None),
    }
}

/// The name of the function of a measure. [`Measure::field`] has its field.
pub fn measure_name(measure: &Measure) -> &'static str {
    match measure {
        Measure::Count => "count",
        Measure::Sum(_) => "sum",
        Measure::Avg(_) => "avg",
        Measure::Min(_) => "min",
        Measure::Max(_) => "max",
    }
}
