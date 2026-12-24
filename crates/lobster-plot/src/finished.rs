//! Plots of numbers that a program already has, for charts with queries of their own.

use lobster_core::Type;

use crate::{Amount, Axis, Group, GroupKind, Kind, Series, Shape};

impl Shape {
    /// A plot with one number of each series for each group. A number that is not finite is a gap.
    ///
    /// Its names become short, as those of each other plot. The caller gives only what its own picture shows, because an export has all of it.
    pub fn of_numbers(
        kind: Kind,
        title: impl Into<String>,
        (x_name, value_name): (&str, &str),
        groups: Vec<String>,
        series: Vec<(Option<String>, Vec<f64>)>,
    ) -> Self {
        let group = |label| Group { label, kind: GroupKind::Value, number: None };
        let count = groups.len();
        let has_split = series.iter().any(|(name, _)| name.is_some());
        let series = series.into_iter().map(|(name, values)| {
            let mut values: Vec<_> = values.into_iter().map(Amount::from_f64).collect();
            // Each group needs a value in each series.
            values.resize(count, None);
            Series { group: name.map(group), values }
        });
        Self {
            kind,
            title: title.into(),
            x_name: x_name.to_owned(),
            split_name: has_split.then(|| "group".to_owned()),
            value_name: value_name.to_owned(),
            x_type: Type::String,
            value_type: Type::Float,
            axis: Axis::Names,
            series: series.collect(),
            groups: groups.into_iter().map(group).collect(),
            points: Vec::new(),
            shown: count as u64,
            of: count as u64,
            without_x: Vec::new(),
            is_of_records: false,
        }
        .with_short_names()
    }
}
