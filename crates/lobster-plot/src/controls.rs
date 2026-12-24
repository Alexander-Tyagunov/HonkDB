//! What a person can select, in the words of both apps, and the change of the other settings.
//!
//! [`controls`] gives the controls that a plot uses. [`Change::apply`] makes the next plot, and its
//! settings fit together again.

use lobster_core::{Column, ID, Type};

use crate::check::is_number;
use crate::{Bars, Bucket, Fields, Kind, Measure, Order, Plot};

/// One control: what it changes, and what a person can select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    /// The word before the control, for example `Split by`.
    pub name: &'static str,
    /// The choices in their order. Two of them never have the same text.
    pub choices: Vec<Choice>,
    /// The position of the choice that the plot has.
    pub selected: Option<usize>,
}

/// One choice of a control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The text for a person.
    pub text: String,
    /// What it does.
    pub change: Change,
}

/// A new value of one setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Another kind of plot.
    Kind(Kind),
    /// Another field for the x axis, the slices or the steps.
    X(String),
    /// Another size of the groups of a time.
    Bucket(Bucket),
    /// Another number on the y axis of a scatter plot.
    Up(String),
    /// Another number of each group.
    Measure(Measure),
    /// Another second field, or none.
    Split(Option<String>),
    /// Another order of bars.
    Order(Order),
    /// Another number of groups. `None` is the usual one.
    Limit(Option<usize>),
}

impl Change {
    /// Makes the next plot. Settings that do not fit the new one change too, see [`fit`].
    pub fn apply(&self, plot: &Plot, columns: &[Column]) -> Plot {
        let mut next = plot.clone();
        match self.clone() {
            Self::Kind(kind) => {
                // The number of a histogram has a group for each value, so it is no good group.
                if is_of_records(&plot.kind) && !is_of_records(&kind) {
                    next.x = None;
                }
                // The parts of a circle have no order in time, and a year has too many months.
                let is_pie = |kind: &Kind| matches!(kind, Kind::Pie { .. });
                if is_pie(&kind) && !is_pie(&plot.kind) && plot.bucket.is_some() {
                    next.x = next.split.take();
                }
                next.kind = kind;
            }
            Self::X(path) => next.x = Some(path),
            Self::Bucket(bucket) => next.bucket = Some(bucket),
            Self::Up(y) => next.kind = Kind::Scatter { y },
            Self::Measure(measure) => next.measure = measure,
            Self::Split(split) => next.split = split,
            Self::Order(order) => next.order = order,
            Self::Limit(limit) => next.limit = limit,
        }
        fit(&next, columns)
    }

    fn is_in(&self, plot: &Plot) -> bool {
        match self {
            Self::Kind(kind) => plot.kind == *kind,
            Self::X(path) => plot.x.as_ref() == Some(path),
            Self::Bucket(bucket) => plot.bucket == Some(*bucket),
            Self::Up(path) => matches!(&plot.kind, Kind::Scatter { y } if y == path),
            Self::Measure(measure) => plot.measure == *measure,
            Self::Split(split) => plot.split == *split,
            Self::Order(order) => plot.order == *order,
            Self::Limit(limit) => plot.limit == *limit,
        }
    }
}

/// The fields that a plot can use, also through one link.
pub fn columns(fields: &Fields<'_>) -> Vec<Column> {
    let mut all = fields.columns().to_vec();
    for column in fields.columns() {
        if let Type::Link(target) = &column.ty
            && let Ok(target) = fields.catalog().collection(target)
        {
            let linked = target.fields.iter().map(|field| Column {
                name: format!("{}.{}", column.name, field.name),
                ty: field.ty.clone(),
            });
            all.extend(linked);
        }
    }
    // The error of `find` is about a name that a query cannot use.
    all.retain(|column| column.ty.has_order() && fields.find(&column.name).is_ok());
    all
}

fn is_category(column: &Column) -> bool {
    matches!(column.ty, Type::String | Type::Bool | Type::Choice(_))
}

/// The id is a number, but it measures nothing.
fn is_measure(column: &Column) -> bool {
    is_number(&column.ty) && column.name != ID
}

/// Returns `true` for a kind that shows single records and not groups of them.
fn is_of_records(kind: &Kind) -> bool {
    matches!(kind, Kind::Scatter { .. } | Kind::Histogram)
}

/// Returns `true` when a field can be on the x axis of a kind.
fn fits_x(kind: &Kind, column: &Column) -> bool {
    if is_of_records(kind) {
        is_measure(column)
    } else if kind.is_ordered() {
        column.ty.is_time() || is_measure(column)
    } else {
        column.name != ID
    }
}

fn can_split(column: &Column) -> bool {
    !column.ty.is_time() && column.name != ID
}

/// Changes the settings that do not fit the kind of the plot. What has no answer stays, and
/// [`crate::check()`] then says what is missing.
pub fn fit(plot: &Plot, columns: &[Column]) -> Plot {
    let mut next = plot.clone();
    let kind = &plot.kind;
    let find = |name: &Option<String>| columns.iter().find(|c| Some(&c.name) == name.as_ref());
    let first = |fits: &dyn Fn(&Column) -> bool| columns.iter().find(|column| fits(column));

    let is_ordered = kind.is_ordered();
    let x = find(&plot.x).filter(|column| fits_x(kind, column)).or_else(|| {
        // A line needs an order, and the time is the best one. Other kinds need names.
        let time = first(&|column| column.ty.is_time() && fits_x(kind, column));
        let names = first(&|column| is_category(column) && fits_x(kind, column));
        let best = if is_ordered { time.or(names) } else { names.or(time) };
        best.or_else(|| first(&|column| fits_x(kind, column)))
    });
    let mut x = x.filter(|_| *kind != Kind::Number);
    let must_split =
        matches!(kind, Kind::Bars(Bars::Grouped | Bars::Stacked | Bars::Share) | Kind::Heatmap);
    let mut split = find(&plot.split).filter(|column| can_split(column) && Some(*column) != x);
    let other = first(&|column| is_category(column) && Some(column) != x);
    if must_split && split.is_none() {
        split = other;
        // The only names go to the second field, when a time can take their place.
        if let (None, Some(time)) = (split, first(&|column| column.ty.is_time())) {
            split = x.filter(|column| is_category(column));
            x = split.map_or(x, |_| Some(time));
        }
    }
    next.x = x.map(|column| column.name.clone());
    let is_time = x.is_some_and(|column| column.ty.is_time());
    next.bucket = is_time.then(|| plot.bucket.unwrap_or(Bucket::Month));

    let split = split.filter(|_| must_split || is_ordered);
    next.split = split.map(|column| column.name.clone());

    let needs_sum = kind.is_whole(next.split.is_some()) || *kind == Kind::Progression;
    if is_of_records(kind) {
        next.measure = Measure::Count;
    } else if needs_sum && !plot.measure.is_sum() {
        next.measure = Measure::Sum(plot.measure.field().unwrap_or_default().to_owned());
    }
    if !matches!(kind, Kind::Bars(_)) || (next.split.is_some() && !next.measure.is_sum()) {
        next.order = Order::Natural;
    }
    next.limit = plot.limit.filter(|limit| limits(kind).1.contains(limit));
    next
}

/// The text for the usual number of groups, and the other numbers to select.
fn limits(kind: &Kind) -> (&'static str, &'static [usize]) {
    match kind {
        Kind::Bars(_) => ("All", &[5, 8, 10, 20, 50]),
        Kind::Heatmap => ("All", &[10, 20, 50]),
        Kind::Pie { .. } => ("6", &[3, 4, 5]),
        Kind::Scatter { .. } => ("2000", &[500, 1_000, 5_000]),
        _ => ("", &[]),
    }
}

/// The controls that the kind of the plot uses. `columns` are those of [`columns`].
pub fn controls(plot: &Plot, columns: &[Column]) -> Vec<Control> {
    let mut all = Vec::new();
    let mut add = |name, choices: Vec<(String, Change)>| {
        let choices = choices.into_iter().map(|(text, change)| Choice { text, change });
        let choices: Vec<Choice> = choices.collect();
        let selected = choices.iter().position(|choice| choice.change.is_in(plot));
        all.push(Control { name, choices, selected });
    };
    let paths = |fits: &dyn Fn(&Column) -> bool, change: &dyn Fn(String) -> Change| {
        let fitting = columns.iter().filter(|column| fits(column));
        let choice = |column: &Column| (column.name.clone(), change(column.name.clone()));
        fitting.map(choice).collect::<Vec<_>>()
    };

    add("Kind", kinds(plot, columns));
    let is_of_records = is_of_records(&plot.kind);
    if plot.x.is_some() {
        let name = if is_of_records { "Across" } else { "By" };
        add(name, paths(&|column| fits_x(&plot.kind, column), &Change::X));
    }
    if plot.bucket.is_some() {
        let sizes = [
            ("day", Bucket::Day),
            ("week", Bucket::Week),
            ("month", Bucket::Month),
            ("quarter", Bucket::Quarter),
            ("year", Bucket::Year),
        ];
        add("Each", sizes.map(|(text, size)| (text.to_owned(), Change::Bucket(size))).into());
    }
    if let Kind::Scatter { .. } = &plot.kind {
        add("Up", paths(&is_measure, &Change::Up));
    }
    let first = columns.iter().find(|column| is_measure(column)).map(|column| column.name.as_str());
    // Another function keeps the field.
    if let Some(field) = plot.measure.field().or(first).filter(|_| !is_of_records) {
        let functions: [(&str, Measure); 5] = [
            ("number of records", Measure::Count),
            ("sum", Measure::Sum(field.to_owned())),
            ("average", Measure::Avg(field.to_owned())),
            ("lowest", Measure::Min(field.to_owned())),
            ("highest", Measure::Max(field.to_owned())),
        ];
        let functions = functions.map(|(text, m)| (text.to_owned(), Change::Measure(m)));
        add("Show", functions.into());
        if plot.measure != Measure::Count {
            let of = |path| Change::Measure(with_field(&plot.measure, path));
            add("Of", paths(&is_measure, &of));
        }
    }
    if plot.split.is_some() || plot.kind.is_ordered() {
        let fits = |column: &Column| can_split(column) && Some(&column.name) != plot.x.as_ref();
        let mut fields = paths(&fits, &|path| Change::Split(Some(path)));
        // A field can have the name `nothing`, and two choices with one text would be the same.
        if plot.kind.is_ordered() {
            let is_taken = fields.iter().any(|(text, _)| text == "nothing");
            let text = if is_taken { "(nothing)" } else { "nothing" };
            fields.insert(0, (text.to_owned(), Change::Split(None)));
        }
        add("Split by", fields);
    }
    if let Kind::Bars(_) = plot.kind {
        let orders = [
            ("by name", Order::Natural),
            ("largest first", Order::Largest),
            ("smallest first", Order::Smallest),
        ];
        add("Order", orders.map(|(text, order)| (text.to_owned(), Change::Order(order))).into());
    }
    let (usual, others) = limits(&plot.kind);
    if !others.is_empty() {
        let others = others.iter().map(|limit| (limit.to_string(), Change::Limit(Some(*limit))));
        let usual = (usual.to_owned(), Change::Limit(None));
        add("At most", std::iter::once(usual).chain(others).collect());
    }
    all
}

fn with_field(measure: &Measure, path: String) -> Measure {
    match measure {
        Measure::Count => Measure::Count,
        Measure::Sum(_) => Measure::Sum(path),
        Measure::Avg(_) => Measure::Avg(path),
        Measure::Min(_) => Measure::Min(path),
        Measure::Max(_) => Measure::Max(path),
    }
}

fn kinds(plot: &Plot, columns: &[Column]) -> Vec<(String, Change)> {
    let numbers = || columns.iter().filter(|column| is_measure(column)).map(|column| &column.name);
    let y = match &plot.kind {
        Kind::Scatter { y } => y.clone(),
        _ => {
            // The x axis keeps its number, or gets the first one.
            let x = numbers().find(|name| plot.x.as_ref() == Some(name)).or(numbers().next());
            let y = numbers().find(|name| x != Some(name)).or(x);
            y.cloned().unwrap_or_default()
        }
    };
    let kinds = [
        ("Bars", Kind::Bars(Bars::Plain)),
        ("Grouped bars", Kind::Bars(Bars::Grouped)),
        ("Stacked bars", Kind::Bars(Bars::Stacked)),
        ("Shares", Kind::Bars(Bars::Share)),
        ("Line", Kind::Line),
        ("Area", Kind::Area),
        ("Progression", Kind::Progression),
        ("Pie", Kind::Pie { donut: false }),
        ("Donut", Kind::Pie { donut: true }),
        ("Points", Kind::Scatter { y }),
        ("Histogram", Kind::Histogram),
        ("Heatmap", Kind::Heatmap),
        ("One number", Kind::Number),
    ];
    // One number against itself is only a straight line.
    let is_scatter = |kind: &Kind| matches!(kind, Kind::Scatter { .. });
    let has_points = is_scatter(&plot.kind) || numbers().nth(1).is_some();
    let useful = kinds.into_iter().filter(|(_, kind)| has_points || !is_scatter(kind));
    useful.map(|(text, kind)| (text.to_owned(), Change::Kind(kind))).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::Source;

    fn columns() -> Vec<Column> {
        let column = |name: &str, ty| Column { name: name.to_owned(), ty };
        vec![
            column(ID, Type::Int),
            column("status", Type::String),
            column("placed", Type::Date),
            column("total", Type::Decimal),
            column("country", Type::String),
            column("weight", Type::Float),
        ]
    }

    fn plot(kind: Kind) -> Plot {
        fit(&Plot::new(Source::Collection("orders".into()), kind), &columns())
    }

    /// Selects a choice by its texts.
    fn select(plot: &Plot, name: &str, text: &str) -> Plot {
        let controls = controls(plot, &columns());
        let control = controls.iter().find(|control| control.name == name).unwrap();
        let choice = control.choices.iter().find(|choice| choice.text == text).unwrap();
        choice.change.apply(plot, &columns())
    }

    #[test]
    fn a_kind_gets_fields_that_fit() {
        let line = plot(Kind::Line);
        assert_eq!((line.x.as_deref(), line.bucket), (Some("placed"), Some(Bucket::Month)));
        assert_eq!(line.split, None);
        let stacked = plot(Kind::Bars(Bars::Stacked));
        assert_eq!(stacked.x.as_deref(), Some("status"));
        assert_eq!(stacked.split.as_deref(), Some("country"));
        assert_eq!(plot(Kind::Histogram).x.as_deref(), Some("total"));
        assert_eq!(plot(Kind::Number).x, None);
    }

    #[test]
    fn a_new_kind_keeps_the_settings_that_fit() {
        let mean = Measure::Avg("total".into());
        let bars = Plot {
            x: Some("country".into()),
            measure: mean.clone(),
            order: Order::Largest,
            limit: Some(20),
            ..plot(Kind::Bars(Bars::Plain))
        };
        assert_eq!(fit(&bars, &columns()), bars);
        let pie = select(&bars, "Kind", "Donut");
        assert_eq!(pie.x.as_deref(), Some("country"));
        // Averages have no total, so a pie of them would be wrong.
        assert_eq!(pie.measure, Measure::Sum("total".into()));
        assert_eq!((pie.order, pie.limit), (Order::Natural, None));
    }

    #[test]
    fn a_kind_of_groups_gets_no_number_of_a_histogram() {
        let heatmap = select(&plot(Kind::Histogram), "Kind", "Heatmap");
        assert_eq!(heatmap.x.as_deref(), Some("status"));
        let line = select(&plot(Kind::Histogram), "Kind", "Line");
        assert_eq!(line.x.as_deref(), Some("placed"));
        // A person can still select it.
        let bars = select(&plot(Kind::Bars(Bars::Plain)), "By", "total");
        assert_eq!(select(&bars, "Kind", "Heatmap").x.as_deref(), Some("total"));
    }

    #[test]
    fn a_pie_shows_names_and_not_months() {
        let line = plot(Kind::Line);
        assert_eq!(select(&line, "Kind", "Pie").x.as_deref(), Some("status"));
        let split = select(&line, "Split by", "country");
        assert_eq!(select(&split, "Kind", "Donut").x.as_deref(), Some("country"));
        // A person can still select the months.
        let months = select(&select(&line, "Kind", "Pie"), "By", "placed");
        assert_eq!(select(&months, "Kind", "Donut").x.as_deref(), Some("placed"));
    }

    #[test]
    fn the_only_names_become_the_second_field_when_there_is_a_time() {
        let few = &columns()[..4];
        let bars = Plot { x: Some("status".into()), ..plot(Kind::Bars(Bars::Plain)) };
        for kind in [Kind::Bars(Bars::Grouped), Kind::Heatmap] {
            let next = Change::Kind(kind).apply(&bars, few);
            assert_eq!(
                (next.x.as_deref(), next.split.as_deref()),
                (Some("placed"), Some("status"))
            );
            assert_eq!(next.bucket, Some(Bucket::Month));
        }
    }

    #[test]
    fn points_have_two_different_numbers() {
        let points = |x: &str| {
            let histogram = Plot { x: Some(x.into()), ..plot(Kind::Histogram) };
            select(&histogram, "Kind", "Points")
        };
        assert_eq!(points("total").kind, Kind::Scatter { y: "weight".into() });
        assert_eq!(points("weight").kind, Kind::Scatter { y: "total".into() });
        let one: Vec<_> = columns().into_iter().filter(|c| c.name != "weight").collect();
        let controls = controls(&fit(&plot(Kind::Histogram), &one), &one);
        assert!(controls[0].choices.iter().all(|choice| choice.text != "Points"));
        assert_eq!(controls[0].choices.len(), 12);
    }

    #[test]
    fn each_control_has_the_choice_of_the_plot_and_no_text_two_times() {
        let names = |plot: &Plot| {
            let mut names = Vec::new();
            for control in controls(plot, &columns()) {
                assert!(control.selected.is_some(), "{} of {:?}", control.name, plot.kind);
                let mut texts: Vec<&str> = control.choices.iter().map(|c| &*c.text).collect();
                let count = texts.len();
                texts.sort_unstable();
                texts.dedup();
                assert_eq!(texts.len(), count, "{}", control.name);
                names.push(control.name);
            }
            names
        };
        assert_eq!(names(&plot(Kind::Number)), ["Kind", "Show"]);
        assert_eq!(names(&plot(Kind::Line)), ["Kind", "By", "Each", "Show", "Split by"]);
        assert_eq!(names(&plot(Kind::Histogram)), ["Kind", "Across"]);
        let points = select(&plot(Kind::Number), "Kind", "Points");
        assert_eq!(names(&points), ["Kind", "Across", "Up", "At most"]);
        let bars = select(&plot(Kind::Bars(Bars::Grouped)), "Show", "average");
        let all = ["Kind", "By", "Show", "Of", "Split by", "Order", "At most"];
        assert_eq!(names(&bars), all);
        assert_eq!(bars.measure, Measure::Avg("total".into()));
    }
}
