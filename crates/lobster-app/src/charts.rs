//! The queries of the charts, and the answer that each chart gives in words.

use lobster_core::{Collection, Date, QueryOptions, Type, Value};
pub use lobster_plot::Measure;
use lobster_plot::{
    Amount, Axis, Bars, Bucket, Fields, GroupKind, MAX_ROWS, Order, Plot, Shape, Source, short_name,
};

use crate::data::Snapshot;
use crate::grid::{self, record_name, zone};
use crate::insights::{self, signed};
use crate::relief::{self, Table};
use crate::scale::{exact, month_name, month_of, month_short, short};

/// A category with more values than this does not fit in a chart.
pub const MAX_GROUPS: usize = 40;
pub const TOP: usize = 8;
/// Bars that differ less than this say nothing.
pub const LEAST_SPREAD: f64 = 1.2;

/// One chart, with the query that made it.
pub struct Chart {
    /// What the chart says.
    pub title: String,
    /// What the chart shows.
    pub what: String,
    pub query: String,
    /// The names of the two axes, for a file.
    pub axes: (String, String),
    pub kind: Kind,
    /// The same chart for the Plot page, or `None` when no kind of plot can show it.
    pub plot: Option<Plot>,
}

pub enum Kind {
    /// One bar for each name, from high to low.
    Bars { bars: Vec<(String, f64)>, total: f64 },
    /// One value for each month without gaps.
    Time(Time),
    /// The change of each name, and the change of all together.
    Changes { bars: Vec<(String, f64)>, net: f64 },
    /// One value for each day of the week. The title talks about the day `answer`.
    Columns { bars: Vec<(String, f64)>, answer: usize },
    /// The part of the total after each part of the records, from the largest.
    Share { points: Vec<(f64, f64)>, of: String },
    /// The number of records in each step from `start`. Half of the records are in `middle`.
    Histogram { start: f64, step: f64, counts: Vec<u32>, middle: (f64, f64) },
}

pub struct Time {
    /// The first month, as a number of months.
    pub first: i64,
    pub values: Vec<f64>,
    /// The first or the last month has only a part of its days.
    pub partial: [bool; 2],
}

/// A number at the top of the page.
pub struct Fact {
    pub name: String,
    pub value: String,
    pub note: String,
}

/// Everything on the page of a collection.
#[derive(Default)]
pub struct Page {
    /// The table on the stage.
    pub table: Option<Table>,
    pub facts: Vec<Fact>,
    pub charts: Vec<Chart>,
}

/// The stage of a query that computes a measure as `n`.
pub fn agg(measure: &Measure) -> String {
    format!("agg n = {}", measure.expression())
}

/// Selects the charts that say something about a collection, and runs their queries.
pub fn select(snapshot: &Snapshot, schema: &Collection, measure: &Measure) -> Page {
    let (name, agg, what) = (&schema.name, agg(measure), measure.name());
    let Ok(fields) = Fields::of_collection(snapshot.catalog(), name) else {
        return Page::default();
    };
    let options = QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() };
    let read = |plot: &Plot| crate::plot::read(snapshot, plot, &fields, &options).ok();
    let plot = |kind, x: &str| Plot {
        x: Some(x.to_owned()),
        ..Plot::new(Source::Collection(name.clone()), kind)
    };
    let mut charts = Vec::new();
    let paths = categories(snapshot, schema);
    for field in schema.fields.iter().filter(|f| f.ty.is_time()) {
        let months = Plot {
            bucket: Some(Bucket::Month),
            measure: measure.clone(),
            ..plot(lobster_plot::Kind::Line, &field.name)
        };
        let Some((query, shape)) = read(&months) else { continue };
        let Some(time) = time(snapshot, name, &field.name, &shape) else { continue };
        let causes = insights::causes(snapshot, schema, &field.name, &time, measure, &paths);
        let weekdays = days(snapshot, name, &field.name)
            .and_then(|days| insights::weekdays(snapshot, schema, &field.name, days, measure));
        charts.push(Chart {
            title: time.answer(),
            what: format!("{what} by month of {}", field.name),
            query,
            axes: (format!("month of {}", plain(&field.name)), what.clone()),
            kind: Kind::Time(time),
            plot: Some(months),
        });
        charts.extend(causes);
        charts.extend(weekdays);
    }
    let total = run(snapshot, &format!("{name} | {agg}"))
        .and_then(|rows| rows.first().and_then(|[sum]| sum.as_f64()))
        .unwrap_or_default();
    let largest = |x: &str| Plot {
        measure: measure.clone(),
        order: Order::Largest,
        ..plot(lobster_plot::Kind::Bars(Bars::Plain), x)
    };
    for path in paths {
        let all = largest(&path);
        let Some((query, shape)) = read(&all) else { continue };
        let mut bars = bars_of(&shape);
        if bars.len() <= MAX_GROUPS
            && bars.iter().filter(|(label, _)| !label.is_empty()).count() > 1
            && fits(bars.iter().map(|bar| bar.1))
            && has_signal(&bars)
        {
            bars.truncate(TOP);
            let title = lead(&bars, total);
            let axes = (plain(&path), what.clone());
            let what = format!("{what} by {}", axes.0);
            let query = format!("{query} | sort -n");
            let plot = Some(Plot { limit: Some(TOP), ..all });
            charts.push(Chart { title, what, query, axes, kind: Kind::Bars { bars, total }, plot });
        }
    }
    for field in &schema.fields {
        let Type::Link(target) = &field.ty else { continue };
        let query = format!("{name} | group {} | {agg} | sort -n | take {TOP}", field.name);
        if let Some(bars) = linked(snapshot, &query, target)
            && bars.len() > 1
            && fits(bars.iter().map(|bar| bar.1))
            && has_signal(&bars)
        {
            let title = lead(&bars, total);
            let axes = (plain(&field.name), what.clone());
            let what = format!("{what} by {}, top {TOP}", axes.0);
            let plot = Some(Plot { limit: Some(TOP), ..largest(&field.name) });
            charts.push(Chart { title, what, query, axes, kind: Kind::Bars { bars, total }, plot });
        }
    }
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty {
            charts.extend(insights::share(snapshot, schema, &field.name, target, measure));
        }
    }
    for field in schema.fields.iter().filter(|f| grid::is_number(&f.ty)) {
        let steps = plot(lobster_plot::Kind::Histogram, &field.name);
        let Some((query, shape)) = read(&steps) else { continue };
        let middle = middle(snapshot, name, &field.name);
        if let Some((low, high)) = middle
            && let Some(kind) = histogram(&shape, (low, high))
        {
            let title = format!("Half are between {} and {}", short(low), short(high));
            let what = format!("Records by {}", field.name);
            let axes = (plain(&field.name), Measure::Count.name());
            charts.push(Chart { title, what, query, axes, kind, plot: Some(steps) });
        }
    }
    let table = relief::select(snapshot, schema, measure);
    Page { table, facts: facts(snapshot, schema, measure, &charts), charts }
}

/// The fields with text or a boolean, in the collection and in the records that it links to.
pub fn categories(snapshot: &Snapshot, schema: &Collection) -> Vec<String> {
    let is_category = |ty: &Type| matches!(ty, Type::String | Type::Bool | Type::Choice(_));
    let own = schema.fields.iter().filter(|f| is_category(&f.ty)).map(|f| f.name.clone());
    let mut paths: Vec<String> = own.collect();
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty
            && let Ok(target) = snapshot.catalog().collection(target)
        {
            let linked = target.fields.iter().filter(|f| is_category(&f.ty));
            paths.extend(linked.map(|f| format!("{}.{}", field.name, f.name)));
        }
    }
    paths
}

/// The name of a group as a plot shows it. A null has no text.
pub fn or_empty(name: &str) -> String {
    if name.is_empty() { "Empty".to_owned() } else { short_name(name) }
}

/// The rows of a query that has `N` columns. The server of a cloud database can send another number.
pub fn run<const N: usize>(snapshot: &Snapshot, query: &str) -> Option<Vec<[Value<'static>; N]>> {
    let rows = snapshot.query(query, &QueryOptions::default()).ok()?.rows;
    rows.into_iter().map(|row| row.try_into().ok()).collect()
}

/// Reads rows of a link and a number. The database sorts them, because a link can have more
/// records than a plot can have groups.
fn linked(snapshot: &Snapshot, query: &str, target: &str) -> Option<Vec<(String, f64)>> {
    let rows = run(snapshot, query)?;
    let named = rows.iter().map(|[id, value]| {
        let name = match id {
            // Two customers can have the same name.
            Value::Int(id) => format!("{} ({id})", record_name(snapshot, target, *id)),
            _ => String::new(),
        };
        (name, value.as_f64().unwrap_or_default())
    });
    Some(named.collect())
}

/// The numbers of the only series. A group without a number has 0.
fn values(shape: &Shape) -> Vec<f64> {
    let values = shape.series.iter().take(1).flat_map(|series| &series.values);
    values.map(|value| value.map_or(0.0, Amount::to_f64)).collect()
}

/// The names and numbers of a plot. The group of the nulls has no text.
fn bars_of(shape: &Shape) -> Vec<(String, f64)> {
    let names = shape.groups.iter().map(|group| match group.kind {
        GroupKind::Empty => String::new(),
        _ => group.label.clone(),
    });
    names.zip(values(shape)).collect()
}

/// Returns `false` when the numbers have no finite sum. No chart can show such a sum or a part of it.
pub fn fits(mut values: impl Iterator<Item = f64>) -> bool {
    values
        .try_fold(0.0, |sum: f64, value| Some(sum + value.abs()).filter(|s| s.is_finite()))
        .is_some()
}

/// Returns `false` when all bars are nearly equal, for example for the ids of orders.
fn has_signal(bars: &[(String, f64)]) -> bool {
    let values = || bars.iter().map(|(_, value)| *value);
    let (low, high) = values().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    low < 0.0 || high > low * LEAST_SPREAD
}

/// The share of the first bar in words.
fn lead(bars: &[(String, f64)], total: f64) -> String {
    let Some((name, value)) = bars.first() else { return String::new() };
    let name = or_empty(name);
    // A share has no meaning when some values are negative.
    if total > 0.0 && *value > 0.0 && bars.iter().all(|(_, v)| *v >= 0.0) {
        return format!(
            "{} is first, with {} of the total",
            sentence(&name),
            percent(value / total)
        );
    }
    format!("{} is first, with {}", sentence(&name), short(*value))
}

/// Starts with a capital letter, also when it starts with a value.
pub fn sentence(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map(|first| first.to_uppercase().chain(rest).collect()).unwrap_or_default()
}

/// The path of a linked field in words: `order placed`.
pub fn plain(path: &str) -> String {
    path.replace(['.', '_'], " ")
}

/// A share as text. A small share does not become 0%.
pub fn percent(part: f64) -> String {
    let value = part * 100.0;
    if value.abs() < 10.0 { format!("{value:.1}%") } else { format!("{value:.0}%") }
}

fn time(snapshot: &Snapshot, name: &str, field: &str, shape: &Shape) -> Option<Time> {
    let values = values(shape);
    // Two points are not a line.
    if values.len() < 3 {
        return None;
    }
    let (first, _, (starts_late, ends_early)) = ends(snapshot, name, field)?;
    Some(Time { first, values, partial: [starts_late, ends_early] })
}

/// The first and the last day.
fn days(snapshot: &Snapshot, name: &str, field: &str) -> Option<(Date, Date)> {
    let ends = run(snapshot, &format!("{name} | agg a = min({field}), b = max({field})"))?;
    let [first, last] = ends.first()?;
    let day = |value: &Value<'_>| match value {
        Value::Date(date) => Some(*date),
        Value::Timestamp(time) => Some(zone(snapshot).date(*time)),
        _ => None,
    };
    Some((day(first)?, day(last)?))
}

/// The first and the last month, and whether each has only a part of its days.
fn ends(snapshot: &Snapshot, name: &str, field: &str) -> Option<(i64, i64, (bool, bool))> {
    let (first, last) = days(snapshot, name, field)?;
    let later = Date::from_days(i64::from(last.days()) + 3);
    let ends_early = later.is_some_and(|later| month_of(later) == month_of(last));
    Some((month_of(first), month_of(last), (first.parts().2 > 3, ends_early)))
}

/// The first and the last month with all their days.
pub fn full_months(snapshot: &Snapshot, name: &str, field: &str) -> Option<(i64, i64)> {
    let (first, last, (starts_late, ends_early)) = ends(snapshot, name, field)?;
    Some((first + i64::from(starts_late), last - i64::from(ends_early)))
}

impl Time {
    /// The months with all their days.
    pub fn full(&self) -> std::ops::Range<usize> {
        usize::from(self.partial[0])..self.values.len() - usize::from(self.partial[1])
    }

    /// The last two months with all their days.
    pub fn last_two(&self) -> Option<(usize, usize)> {
        let full = self.full();
        (full.len() >= 2).then(|| (full.end - 2, full.end - 1))
    }

    /// The full month with the highest value.
    pub fn highest(&self) -> Option<usize> {
        self.full().max_by(|a, b| self.values[*a].total_cmp(&self.values[*b]))
    }

    fn answer(&self) -> String {
        let best = self.highest().unwrap_or_default();
        let month = month_name(self.first + best as i64);
        format!("{month} was the highest, with {}", short(self.values[best]))
    }
}

/// Half of the records are between these two values.
fn middle(snapshot: &Snapshot, name: &str, field: &str) -> Option<(f64, f64)> {
    let query = format!("{name} | where {field} != null | select {field} | sort {field}");
    let rows = run(snapshot, &query)?;
    let value = |i: usize| rows.get(i).and_then(|[value]| value.as_f64());
    Some((value(rows.len() / 4)?, value(rows.len() * 3 / 4)?))
}

fn histogram(shape: &Shape, middle: (f64, f64)) -> Option<Kind> {
    let Axis::Steps(bins) = shape.axis else { return None };
    let counts: Vec<u32> = values(shape).into_iter().map(|count| count as u32).collect();
    if !has_form(&counts) {
        return None;
    }
    let start = bins.edge(0).to_f64();
    Some(Kind::Histogram { start, step: bins.edge(1).to_f64() - start, counts, middle })
}

/// Returns `false` when each step has nearly the same number of records, for example for an id.
/// That is no answer.
fn has_form(counts: &[u32]) -> bool {
    let Some(most) = counts.iter().max().filter(|_| counts.len() > 1) else { return false };
    // The numbers can start and end inside of a step, so the two ends can be lower.
    let inner = if counts.len() > 2 { &counts[1..counts.len() - 1] } else { counts };
    let least = inner.iter().filter(|count| **count > 0).min().unwrap_or(&0);
    f64::from(*most) >= f64::from(*least) * LEAST_SPREAD
}

/// The middle of sorted values.
fn median(sorted: &[f64]) -> f64 {
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        f64::midpoint(sorted[middle - 1], sorted[middle])
    }
}

fn facts(
    snapshot: &Snapshot,
    schema: &Collection,
    measure: &Measure,
    charts: &[Chart],
) -> Vec<Fact> {
    let mut facts = Vec::new();
    if let Measure::Sum(field) = measure
        && let Some(rows) = run(
            snapshot,
            &format!("{} | where {field} != null | select {field} | sort {field}", schema.name),
        )
    {
        let values: Vec<f64> = rows.iter().filter_map(|[value]| value.as_f64()).collect();
        if !values.is_empty() {
            let sum: f64 = values.iter().sum();
            let average = sum / values.len() as f64;
            let (value, note, average) = if fits(values.iter().copied()) {
                (short(sum), exact(sum), format!("average {}", short(average)))
            } else {
                // The page has no other place that says why a chart is missing.
                let note = "too large to draw, so some charts are missing";
                ("Too large".to_owned(), note.to_owned(), String::new())
            };
            facts.push(Fact { name: format!("Sum of {field}"), value, note });
            facts.push(Fact {
                name: format!("Typical {field}"),
                value: short(median(&values)),
                note: average,
            });
        }
    }
    let time = charts.iter().find_map(|c| match &c.kind {
        Kind::Time(time) => Some(time),
        _ => None,
    });
    if let Some(time) = time
        && let Some((earlier, last)) = time.last_two()
    {
        let (now, before) = (time.values[last], time.values[earlier]);
        let month = |i: usize| time.first + i as i64;
        // Short, because four of these stand in one line.
        let since = |i| format!("{} since {}", month_short(month(last)), month_name(month(i)));
        if before > 0.0 {
            facts.push(Fact {
                name: since(earlier),
                value: signed(now / before - 1.0),
                note: format!("{} after {}", short(now), short(before)),
            });
        }
        if let Some((year, change)) = insights::year_before(time) {
            facts.push(Fact {
                name: since(year),
                value: signed(change),
                note: format!("{} after {}", short(now), short(time.values[year])),
            });
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_with_a_part_of_its_days_is_not_the_answer() {
        let time = Time { first: 24_300, values: vec![9.0, 2.0, 5.0, 8.0], partial: [true, true] };
        assert_eq!(time.answer(), "Mar 2025 was the highest, with 5");
    }

    #[test]
    fn equal_bars_are_not_a_chart() {
        let bars = |values: &[f64]| values.iter().map(|v| (String::new(), *v)).collect::<Vec<_>>();
        assert!(!has_signal(&bars(&[12.0, 12.0, 12.0])));
        assert!(!has_signal(&bars(&[666.0, 663.0, 637.0])));
        assert!(has_signal(&bars(&[93.0, 39.0])));
    }

    #[test]
    fn numbers_without_a_finite_sum_do_not_fit() {
        assert!(fits([1e308, -1.0].into_iter()));
        assert!(!fits([1e308, 1e308].into_iter()));
        assert!(!fits([1e308, -1e308].into_iter()), "the distance between them is infinite too");
    }

    #[test]
    fn a_histogram_of_ids_has_no_form() {
        assert!(!has_form(&[40, 100, 101, 100, 7]));
        assert!(has_form(&[900, 100, 101, 100, 7]));
        assert!(has_form(&[5, 40, 100, 35, 2]));
        assert!(!has_form(&[12]));
    }

    #[test]
    fn the_median_is_the_middle() {
        assert_eq!(median(&[1.0, 2.0, 9.0]), 2.0);
        assert_eq!(median(&[1.0, 2.0, 4.0, 9.0]), 3.0);
    }

    #[test]
    fn a_name_has_no_signs_that_turn_a_text() {
        let bars = [("pa\u{202e}id".to_owned(), 30.0), ("open".to_owned(), 10.0)];
        assert_eq!(lead(&bars, 40.0), "Paid is first, with 75% of the total");
        assert_eq!(or_empty("\u{200f}"), "Empty text");
        assert_eq!(or_empty(""), "Empty");
    }

    #[test]
    fn a_share_needs_positive_values() {
        let bars = |b: f64| vec![("paid".to_owned(), 30.0), ("open".to_owned(), b)];
        assert_eq!(lead(&bars(10.0), 40.0), "Paid is first, with 75% of the total");
        assert_eq!(lead(&bars(-10.0), 20.0), "Paid is first, with 30");
    }
}
