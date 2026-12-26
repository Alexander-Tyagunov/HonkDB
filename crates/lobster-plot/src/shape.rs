//! The finished numbers of a plot.

use std::collections::BTreeSet;

use lobster_core::{Date, ErrorCode, InputError, QueryResult, Type, Value};

use crate::amount::numbers_too_large;
use crate::cloud::MAX_NUMBER;
use crate::grid::{Grid, Line, Naming, fold, total};
use crate::linked::Names;
use crate::name::{short_name, shorten};
use crate::plot::in_words;
use crate::query::{COUNT, SPLIT, SPLIT_NAME, VALUE, X, X_NAME, check_columns};
use crate::small::{Behind, LEAST, hide, merge, split_counts};
use crate::{
    Amount, Bins, Bucket, Fields, Group, GroupKind, Kind, MAX_GROUPS, MAX_ROWS, MAX_SLICES, Order,
    Plot, Result, Series, check, scale,
};

/// A plot that is ready to draw. Everything in it is part of the picture or of its notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The kind of the plot.
    pub kind: Kind,
    /// What the plot shows: `Sum of total by placed`.
    pub title: String,
    /// The name of the x axis. It is empty for one number.
    pub x_name: String,
    /// The name of the split field.
    pub split_name: Option<String>,
    /// The name of the numbers.
    pub value_name: String,
    /// The type of the x axis of a scatter plot, a histogram or a line over numbers.
    pub x_type: Type,
    /// The type of the numbers, with the currency.
    pub value_type: Type,
    /// The meaning of the x axis.
    pub axis: Axis,
    /// The groups along the x axis, or the slices. One number has none.
    pub groups: Vec<Group>,
    /// At least one series, except for a scatter plot.
    pub series: Vec<Series>,
    /// The points of a scatter plot.
    pub points: Vec<(Amount, Amount)>,
    /// The number of groups or points in the picture.
    pub shown: u64,
    /// The number of groups or points in the data. A picture with fewer of them must say so.
    pub of: u64,
    /// The records without a place on the x axis: one number for each series, or nothing.
    pub without_x: Vec<Option<Amount>>,
    /// Each number is the value of one record, and not of a group.
    pub is_of_records: bool,
    /// Its numbers have all their digits. A frame has only those that the picture shows.
    pub(crate) has_all_digits: bool,
}

/// What the places on the x axis are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Names, each with the same space.
    Names,
    /// Numbers, with their distance.
    Numbers,
    /// Dates without a gap.
    Time(Bucket),
    /// Steps of a number.
    Steps(Bins),
}

/// What the answer to [`crate::first_query`] says.
#[derive(Default)]
pub(crate) struct Known {
    pub count: u64,
    pub without_x: u64,
    pub bins: Option<Bins>,
    /// The first and the last day of the x axis.
    pub days: Option<(Date, Date)>,
}

impl Known {
    pub(crate) fn read(
        plot: &Plot,
        fields: &Fields<'_>,
        first: Option<&QueryResult>,
    ) -> Result<Self> {
        let has_points = matches!(plot.kind, Kind::Scatter { .. } | Kind::Histogram);
        if !has_points && plot.bucket.is_none() {
            return Ok(Self::default());
        }
        let wrong = || InputError::new("the plot needs the answer to its first query");
        let first = first.ok_or_else(wrong)?;
        let columns: &[&str] = match plot.kind {
            Kind::Scatter { .. } => &["n"],
            Kind::Histogram => &["n", "k", "a", "b"],
            _ => &["a", "b"],
        };
        check_columns(&first.columns, columns)?;
        let row = first.rows.first().ok_or_else(wrong)?;
        if !has_points {
            let days = match row.as_slice() {
                [Value::Date(first), Value::Date(last)] => Some((*first, *last)),
                [Value::Null, Value::Null] => None,
                _ => return Err(wrong()),
            };
            return Ok(Self { days, ..Self::default() });
        }
        let count = |i: usize| match row.get(i) {
            Some(Value::Int(count)) => u64::try_from(*count).map_err(|_| wrong()),
            _ => Err(wrong()),
        };
        if plot.kind != Kind::Histogram {
            return Ok(Self { count: count(0)?, ..Self::default() });
        }
        let [_, _, low, high] = row.as_slice() else { return Err(wrong()) };
        let bins = match (Amount::read(low)?, Amount::read(high)?) {
            (Some(low), Some(high)) => {
                let ty = fields.find(plot.x.as_deref().unwrap_or_default())?;
                Some(Bins::new(low, high, &ty)?)
            }
            _ => None,
        };
        let known = count(1)?;
        let without_x = count(0)?.saturating_sub(known);
        Ok(Self { count: known, without_x, bins, days: None })
    }
}

/// Makes the series of a plot from the answer to [`crate::query()`]. `first` is the answer to
/// [`crate::first_query`].
///
/// # Errors
///
/// Returns an error when the plot would be wrong or not complete, with a reason for a person.
pub fn shape(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
    answer: &QueryResult,
) -> Result<Shape> {
    finish(plot, fields, first, answer, Shown::All)
}

/// The same plot from the answer to [`crate::counted_query`], without the numbers of small groups.
///
/// A group with fewer than [`LEAST`] records goes into the others, or is not there. No other number
/// has such a group in it by itself: a running total and a share have only the numbers that the plot
/// shows. The points of a scatter plot are single records, and they stay.
///
/// # Errors
///
/// As [`shape`]. The text of an error can tell about a small group, so only the owner may read it.
pub fn shape_of_large_groups(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
    answer: &QueryResult,
) -> Result<Shape> {
    finish(plot, fields, first, answer, Shown::Large)
}

/// What an owner confirmed for the x axis and for the split, see [`Shape::names`].
pub type GroupNames = [BTreeSet<String>; 2];

/// As [`shape_of_large_groups`], and a group has its name only when the owner confirmed it. A new one
/// goes into the others, or is not there. So nobody can put a text into a page that everybody can open
/// with a new record. [`Plot::public_error`] says which plots cannot have this.
///
/// # Errors
///
/// As [`shape_of_large_groups`].
pub fn shape_of_known_groups(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
    answer: &QueryResult,
    names: &GroupNames,
) -> Result<Shape> {
    if let Some(error) = plot.public_error() {
        return Err(InputError::new(error));
    }
    finish(plot, fields, first, answer, Shown::Known(names))
}

/// Which groups a plot shows by themselves.
#[derive(Clone, Copy)]
enum Shown<'a> {
    All,
    Large,
    /// The large ones with these names.
    Known(&'a GroupNames),
}

/// The two columns of groups with their names.
fn naming<'a>(plot: &Plot, fields: &Fields<'_>, shown: Shown<'a>) -> Result<[Naming<'a>; 2]> {
    let [x, split] = Names::of(plot, fields)?;
    let known = |i: usize| match shown {
        Shown::Known(names) => Some(&names[i]),
        _ => None,
    };
    let is_limited = |path: &Option<String>| {
        let ty = path.as_deref().map(|path| fields.find(path)).transpose()?;
        Ok(ty.is_none_or(|ty| ty.is_time() || matches!(ty, Type::Bool | Type::Choice(_))))
    };
    Ok([
        Naming { link: x, is_limited: is_limited(&plot.x)?, known: known(0) },
        Naming { link: split, is_limited: is_limited(&plot.split)?, known: known(1) },
    ])
}

/// The rows of an answer, and the records of each row for a plot without small groups.
#[derive(Clone, Copy)]
struct Rows<'a> {
    rows: &'a [Vec<Value<'static>>],
    counts: Option<&'a [u64]>,
}

fn finish(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
    answer: &QueryResult,
    shown: Shown<'_>,
) -> Result<Shape> {
    check(plot, fields)?;
    if answer.stats.truncated || answer.rows.len() > MAX_ROWS {
        return Err(InputError::new("there are too many groups for a complete plot")
            .code(ErrorCode::QueryTooLarge)
            .hint("select larger groups, or filter the records first"));
    }
    let only_large = !matches!(shown, Shown::All);
    let names = naming(plot, fields, shown)?;
    let mut expected = Vec::new();
    expected.extend(names[0].link.is_some().then_some(X_NAME));
    expected.extend((plot.kind != Kind::Number).then_some(X));
    expected.extend(names[1].link.is_some().then_some(SPLIT_NAME));
    expected.extend(plot.split.is_some().then_some(SPLIT));
    expected.push(VALUE);
    let has_counts = only_large && !matches!(plot.kind, Kind::Scatter { .. });
    expected.extend(has_counts.then_some(COUNT));
    check_columns(&answer.columns, &expected)?;
    let known = Known::read(plot, fields, first)?;
    let shape = empty_shape(plot, fields, answer)?;
    let split = if has_counts { Some(split_counts(&answer.rows)?) } else { None };
    let rows = match &split {
        Some((rows, counts)) => Rows { rows, counts: Some(counts) },
        None => Rows { rows: &answer.rows, counts: None },
    };
    let shape = match plot.kind {
        Kind::Number => number(shape, rows)?,
        Kind::Scatter { .. } => scatter(shape, answer, &known)?,
        Kind::Histogram => histogram(shape, rows, &known)?,
        _ => with_names(groups(shape, plot, rows, &names, known.days)?, &names, only_large),
    };
    Ok(shape.with_short_names())
}

impl Shape {
    /// The groups in the picture that a new record can make, with the key and the label of each. The
    /// first ones are of the x axis, and the others of the split.
    pub fn names(&self) -> [Vec<(&str, &str)>; 2] {
        fn pair(group: &Group) -> Option<(&str, &str)> {
            Some((group.key.as_deref()?, &group.label))
        }
        let series = self.series.iter().filter_map(|series| series.group.as_ref());
        [self.groups.iter().filter_map(pair).collect(), series.filter_map(pair).collect()]
    }

    /// Makes all names short and safe, before a picture, a table or a file has them.
    pub(crate) fn with_short_names(mut self) -> Self {
        let names = [&mut self.title, &mut self.x_name, &mut self.value_name];
        for name in names.into_iter().chain(&mut self.split_name) {
            *name = short_name(name);
        }
        shorten(self.groups.iter_mut().map(label));
        shorten(self.series.iter_mut().filter_map(|series| series.group.as_mut()).map(label));
        self
    }
}

/// The name of a group, and `false` when it is a text of this program.
fn label(group: &mut Group) -> (&mut String, bool) {
    (&mut group.label, group.kind == GroupKind::Value)
}

fn empty_shape(plot: &Plot, fields: &Fields<'_>, answer: &QueryResult) -> Result<Shape> {
    let x_name = plot.x.as_deref().map(in_words).unwrap_or_default();
    let split_name = plot.split.as_deref().map(in_words);
    let value_name = match &plot.kind {
        Kind::Scatter { y } => in_words(y),
        // The numbers of a progression are not those of its groups.
        Kind::Progression => {
            let name = plot.measure.name();
            format!("Running {}{}", name[..1].to_lowercase(), &name[1..])
        }
        _ => plot.measure.name(),
    };
    let title = title_of(&value_name, &x_name, split_name.as_deref());
    let x_type = plot.x.as_deref().map_or(Ok(Type::String), |x| fields.find(x))?;
    let axis = match plot.bucket {
        Some(bucket) => Axis::Time(bucket),
        None if plot.kind.is_ordered() || matches!(plot.kind, Kind::Scatter { .. }) => {
            Axis::Numbers
        }
        None => Axis::Names,
    };
    let value = answer.columns.iter().find(|column| column.name == VALUE);
    Ok(Shape {
        kind: plot.kind.clone(),
        title,
        x_name,
        split_name,
        value_name,
        x_type,
        value_type: value.map_or(Type::Int, |column| column.ty.clone()),
        axis,
        groups: Vec::new(),
        series: Vec::new(),
        points: Vec::new(),
        shown: 0,
        of: 0,
        without_x: Vec::new(),
        is_of_records: plot.is_of_records(),
        has_all_digits: true,
    })
}

fn title_of(value: &str, x: &str, split: Option<&str>) -> String {
    let by = if x.is_empty() { String::new() } else { format!(" by {x}") };
    let and = split.map(|split| format!(" and {split}")).unwrap_or_default();
    format!("{value}{by}{and}")
}

/// Finishes the groups that are linked records. The names of the axes say what the plot shows of
/// them, because a person reads these names before an export. A plot for other people gets new
/// numbers later, and then two names can be equal. So its names always say that it can show an id.
fn with_names(mut shape: Shape, [x, split]: &[Naming<'_>; 2], can_change: bool) -> Shape {
    let shown = |names: &Names, has_id| {
        let name = in_words(&names.path);
        if has_id || can_change { format!("{name} and id") } else { name }
    };
    if let Some(names) = &x.link {
        shape.x_name = shown(names, names.separate(shape.groups.iter_mut()));
    }
    if let Some(names) = &split.link {
        let groups = shape.series.iter_mut().filter_map(|series| series.group.as_mut());
        shape.split_name = Some(shown(names, names.separate(groups)));
    }
    shape.title = title_of(&shape.value_name, &shape.x_name, shape.split_name.as_deref());
    shape
}

fn number(shape: Shape, Rows { rows, counts }: Rows<'_>) -> Result<Shape> {
    let [row] = rows else {
        return Err(InputError::new("the answer is not one number"));
    };
    let value = row.first().map_or(Ok(None), Amount::read)?;
    let value = value.filter(|_| counts.is_none_or(|counts| counts[0] >= LEAST));
    Ok(Shape { series: vec![Series { group: None, values: vec![value] }], ..shape })
}

fn scatter(shape: Shape, answer: &QueryResult, known: &Known) -> Result<Shape> {
    let mut points = Vec::with_capacity(answer.rows.len());
    for row in &answer.rows {
        let [x, y] = row.as_slice() else { return Err(changed()) };
        points.push((Amount::read(x)?.ok_or_else(changed)?, Amount::read(y)?.ok_or_else(changed)?));
    }
    // The order must not tell the order of the records.
    points.sort_by(|a, b| a.0.compare(b.0).then(a.1.compare(b.1)));
    let shown = points.len() as u64;
    if shown > known.count {
        return Err(changed());
    }
    Ok(Shape { points, shown, of: known.count, ..shape })
}

fn histogram(shape: Shape, Rows { rows, counts }: Rows<'_>, known: &Known) -> Result<Shape> {
    let least = if counts.is_some() { LEAST } else { 0 };
    let without_x = if known.without_x < least { 0 } else { known.without_x };
    let Some(mut bins) = known.bins else {
        let series = vec![Series { group: None, values: Vec::new() }];
        return Ok(Shape { series, without_x: records(without_x), ..shape });
    };
    let mut counts = vec![Amount::ZERO; bins.count()];
    for row in rows {
        let [step, count] = row.as_slice() else { return Err(changed()) };
        let step = Amount::read(step)?.and_then(|step| bins.position(step)).ok_or_else(changed)?;
        counts[step] = counts[step].plus(Amount::read(count)?.ok_or_else(changed)?)?;
    }
    let sum = total(counts.iter().copied().map(Some))?;
    if sum != Some(Amount::from_count(known.count)) {
        return Err(changed());
    }
    let least = Amount::from_count(least);
    let mut values: Vec<Option<Amount>> =
        counts.into_iter().map(|count| Some(count).filter(|c| c.compare(least).is_ge())).collect();
    // A step without a number at an end would tell the lowest or the highest record.
    let first = values.iter().position(Option::is_some).unwrap_or(values.len());
    let end = values.iter().rposition(Option::is_some).map_or(first, |last| last + 1);
    values = values[first..end].to_vec();
    bins = bins.part(first..end);
    let edge = |i: usize| scale::with_separators(&bins.edge(i).show(&shape.x_type));
    let group = |i: usize| Group::new(format!("{} to {}", edge(i), edge(i + 1)), GroupKind::Value);
    let groups: Vec<Group> = (0..bins.count()).map(group).collect();
    let shown = groups.len() as u64;
    Ok(Shape {
        axis: Axis::Steps(bins),
        groups,
        series: vec![Series { group: None, values }],
        without_x: records(without_x),
        shown,
        of: shown,
        ..shape
    })
}

fn records(count: u64) -> Vec<Option<Amount>> {
    if count == 0 { Vec::new() } else { vec![Some(Amount::from_count(count))] }
}

fn changed() -> InputError {
    InputError::new("the two answers of the plot do not belong together")
        .hint("run both queries on the same snapshot")
}

fn groups(
    shape: Shape,
    plot: &Plot,
    Rows { rows, counts }: Rows<'_>,
    names: &[Naming<'_>; 2],
    days: Option<(Date, Date)>,
) -> Result<Shape> {
    let is_sum = plot.measure.is_sum();
    let only_large = counts.is_some();
    let is_pie = matches!(plot.kind, Kind::Pie { .. });
    let Grid { series, mut lines } =
        Grid::read(rows, counts, names, plot.bucket, plot.split.is_some(), is_sum)?;
    // Before a small group goes away: the group after it is then the first one, and it is complete.
    if let Some(bucket) = plot.bucket {
        mark_parts(&mut lines, bucket, days)?;
    }
    // A pie has a rest of its own, see `slices`.
    if only_large && !is_pie {
        // A small month has no place among the others, so it is a gap.
        if plot.bucket.is_none() && !plot.kind.is_ordered() {
            lines = merge(lines, is_sum)?;
        }
        hide(&mut lines);
    }
    if plot.kind.is_whole(plot.split.is_some())
        && lines.iter().flat_map(|line| &line.values).flatten().any(|value| value.is_negative())
    {
        return Err(InputError::new(format!("{} cannot show negative numbers", plot.kind.name()))
            .hint("select bars, grouped bars or a line"));
    }
    let mut without_x = Vec::new();
    // A null comes first in an answer.
    if let Some(at) = lines.iter().position(|line| line.group.kind == GroupKind::Empty) {
        let empty = lines.remove(at);
        if plot.kind.is_ordered() {
            without_x = empty.values;
        } else {
            lines.push(empty);
        }
    }
    if is_pie {
        lines = slices(lines, plot.limit.unwrap_or(MAX_SLICES), only_large)?;
    } else if plot.order != Order::Natural {
        sort(&mut lines, plot.order)?;
    } else if let Some(bucket) = plot.bucket {
        let missing = (is_sum && !only_large).then_some(Amount::ZERO);
        lines = without_gaps(lines, bucket, missing, series.len())?;
    }
    let of = lines.len() as u64;
    if let Some(limit) = plot.limit {
        lines.truncate(limit);
    }
    if lines.len() > MAX_GROUPS {
        return Err(InputError::new(format!("there are {of} groups, and {MAX_GROUPS} fit"))
            .code(ErrorCode::QueryTooLarge)
            .hint("set a limit, select larger groups, or filter the records"));
    }
    if plot.kind == Kind::Progression {
        add_up(&mut lines, series.len())?;
    }
    if plot.kind.is_whole(plot.split.is_some()) {
        // The picture puts all numbers of a group on top of each other, so their sum must fit too, also
        // after a frame rounded them up.
        for line in &lines {
            if line.total()?.is_some_and(|sum| sum.to_f64() > MAX_NUMBER) {
                return Err(numbers_too_large());
            }
        }
    }
    let series = series.into_iter().enumerate().map(|(i, group)| Series {
        group,
        values: lines.iter().map(|line| line.values[i]).collect(),
    });
    let series = series.collect();
    let shown = lines.len() as u64;
    let groups = lines.into_iter().map(|line| line.group).collect();
    Ok(Shape { groups, series, shown, of, without_x, ..shape })
}

/// Finds the first and the last group of dates, and marks each one with only a part of its days.
fn mark_parts(lines: &mut [Line], bucket: Bucket, days: Option<(Date, Date)>) -> Result<()> {
    let places = || lines.iter().filter_map(|line| line.place);
    let ends = days.map(|(first, last)| bucket.ends(first, last));
    let found = places().min().zip(places().max());
    if ends.map(|[(first, _), (last, _)]| (first, last)) != found {
        return Err(changed());
    }
    let parts = ends.into_iter().flatten().filter(|(_, is_part)| *is_part);
    let parts: Vec<i64> = parts.map(|(place, _)| place).collect();
    let is_part = |line: &&mut Line| line.place.is_some_and(|place| parts.contains(&place));
    lines.iter_mut().filter(is_part).for_each(|line| line.group.mark_part());
    Ok(())
}

/// The largest slices, and one for the rest.
fn slices(lines: Vec<Line>, max: usize, only_large: bool) -> Result<Vec<Line>> {
    let mut totals = Vec::with_capacity(lines.len());
    for line in &lines {
        totals.push(line.total()?.unwrap_or(Amount::ZERO));
    }
    let sum = total(totals.iter().copied().map(Some))?;
    if sum == Some(Amount::ZERO) {
        return Err(InputError::new("all numbers are 0, so a pie has no slices"));
    }
    let behind: Vec<Behind> = lines.iter().map(Line::behind).collect();
    let behind = only_large.then_some(behind.as_slice());
    let groups = lines.into_iter().map(|line| line.group).collect();
    let (groups, position) = fold(groups, &totals, behind, max, true)?;
    let mut sums = vec![Amount::ZERO; groups.len()];
    for (at, value) in position.into_iter().zip(totals) {
        let Some(at) = at else { continue };
        sums[at] = sums[at].plus(value)?;
    }
    let slice =
        |(group, sum)| Line { group, place: None, values: vec![Some(sum)], counts: vec![0] };
    Ok(groups.into_iter().zip(sums).map(slice).collect())
}

/// Sorts by the total. A group without a number comes last.
fn sort(lines: &mut Vec<Line>, order: Order) -> Result<()> {
    let mut sorted = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        sorted.push((line.total()?, line));
    }
    sorted.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) if order == Order::Largest => b.compare(*a),
        (Some(a), Some(b)) => a.compare(*b),
        _ => a.is_none().cmp(&b.is_none()),
    });
    lines.extend(sorted.into_iter().map(|(_, line)| line));
    Ok(())
}

/// Adds the dates that have no records, so that a gap in the data is a gap in the picture.
fn without_gaps(
    lines: Vec<Line>,
    bucket: Bucket,
    missing: Option<Amount>,
    series: usize,
) -> Result<Vec<Line>> {
    let places = || lines.iter().filter_map(|line| line.place);
    let (Some(first), Some(last)) = (places().min(), places().max()) else { return Ok(lines) };
    // One wrong year in the data can make a range of thousands of years.
    let count = usize::try_from(last - first + 1).unwrap_or(usize::MAX);
    if count > MAX_GROUPS {
        let label = |place| bucket.label(place).unwrap_or_default();
        let text = format!(
            "from {} to {} there are {count} groups, and {MAX_GROUPS} fit",
            label(first),
            label(last)
        );
        return Err(InputError::new(text)
            .code(ErrorCode::QueryTooLarge)
            .hint("select larger groups, or filter the dates"));
    }
    let mut all = Vec::with_capacity(count + 1);
    for place in first..=last {
        let label = bucket.label(place).unwrap_or_default();
        all.push(Line {
            group: Group::new(label, GroupKind::Value),
            place: Some(place),
            values: vec![missing; series],
            counts: vec![0; series],
        });
    }
    let mut empty = None;
    for line in lines {
        match line.place {
            Some(place) => all[(place - first) as usize] = line,
            None => empty = Some(line),
        }
    }
    all.extend(empty);
    Ok(all)
}

/// Changes each number to the total until there.
fn add_up(lines: &mut [Line], series: usize) -> Result<()> {
    let mut sums = vec![Amount::ZERO; series];
    for line in lines {
        for (sum, value) in sums.iter_mut().zip(&mut line.values) {
            *sum = sum.plus(value.unwrap_or(Amount::ZERO))?;
            *value = Some(*sum);
        }
    }
    Ok(())
}
