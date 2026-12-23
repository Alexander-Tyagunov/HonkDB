//! The queries of the charts, and the answer that each chart gives in words.

use lobster_core::{Collection, Date, QueryOptions, QueryResult, Snapshot, Type, Value};

use crate::grid::{self, record_name, with_separators, zone};
use crate::insights::{self, signed};
use crate::relief::{self, Table};
use crate::scale::{exact, month_name, month_of, month_short, parse_month, short};

/// A category with more values than this does not fit in a chart.
pub const MAX_GROUPS: usize = 40;
pub const TOP: usize = 8;
const BINS: usize = 32;
/// Bars that differ less than this say nothing.
pub const LEAST_SPREAD: f64 = 1.2;

/// One chart, with the query that made it.
pub struct Chart {
    /// What the chart says.
    pub title: String,
    /// What the chart shows.
    pub what: String,
    pub query: String,
    pub kind: Kind,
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

/// What a chart measures.
#[derive(Clone, PartialEq, Eq)]
pub enum Measure {
    Count,
    Sum(String),
}

impl Measure {
    pub fn name(&self) -> String {
        match self {
            Self::Count => "Number of records".into(),
            Self::Sum(field) => format!("Sum of {field}"),
        }
    }

    pub fn agg(&self) -> String {
        match self {
            Self::Count => "agg n = count()".into(),
            Self::Sum(field) => format!("agg n = sum({field})"),
        }
    }
}

/// Selects the charts that say something about a collection, and runs their queries.
pub fn select(snapshot: &Snapshot, schema: &Collection, measure: &Measure) -> Page {
    let (name, agg, what) = (&schema.name, measure.agg(), measure.name());
    let mut charts = Vec::new();
    let paths = categories(snapshot, schema);
    let is_date = |ty: &Type| matches!(ty, Type::Date | Type::Timestamp);
    for field in schema.fields.iter().filter(|f| is_date(&f.ty)) {
        let query =
            format!("{name} | where {0} != null | group t = month({0}) | {agg}", field.name);
        let Some(time) = time(snapshot, name, &field.name, &query) else { continue };
        let causes = insights::causes(snapshot, schema, &field.name, &time, measure, &paths);
        let weekdays = days(snapshot, name, &field.name)
            .and_then(|days| insights::weekdays(snapshot, schema, &field.name, days, measure));
        charts.push(Chart {
            title: time.answer(),
            what: format!("{what} by month of {}", field.name),
            query,
            kind: Kind::Time(time),
        });
        charts.extend(causes);
        charts.extend(weekdays);
    }
    let total = run(snapshot, &format!("{name} | {agg}"))
        .and_then(|r| r.rows.first()?.first()?.as_f64())
        .unwrap_or_default();
    for path in paths {
        let query = format!("{name} | group {path} | {agg} | sort -n");
        if let Some(mut bars) = groups(snapshot, &query, None)
            && bars.len() <= MAX_GROUPS
            && bars.iter().filter(|(label, _)| !label.is_empty()).count() > 1
            && has_signal(&bars)
        {
            bars.truncate(TOP);
            let title = lead(&bars, total);
            let what = format!("{what} by {}", plain(&path));
            charts.push(Chart { title, what, query, kind: Kind::Bars { bars, total } });
        }
    }
    for field in &schema.fields {
        let Type::Link(target) = &field.ty else { continue };
        let query = format!("{name} | group {} | {agg} | sort -n | take {TOP}", field.name);
        if let Some(bars) = groups(snapshot, &query, Some(target))
            && bars.len() > 1
            && has_signal(&bars)
        {
            let title = lead(&bars, total);
            let what = format!("{what} by {}, top {TOP}", plain(&field.name));
            charts.push(Chart { title, what, query, kind: Kind::Bars { bars, total } });
        }
    }
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty {
            charts.extend(insights::share(snapshot, schema, &field.name, target, measure));
        }
    }
    for field in schema.fields.iter().filter(|f| grid::is_number(&f.ty)) {
        let query = format!("{name} | select {}", field.name);
        if let Some(kind) = run(snapshot, &query).and_then(|result| histogram(&result))
            && let Kind::Histogram { middle: (low, high), .. } = kind
        {
            let title = format!("Half are between {} and {}", short(low), short(high));
            let what = format!("Records by {}", field.name);
            charts.push(Chart { title, what, query, kind });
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

/// The name of a group. A null has no text.
pub fn or_empty(name: &str) -> &str {
    if name.is_empty() { "Empty" } else { name }
}

pub fn run(snapshot: &Snapshot, query: &str) -> Option<QueryResult> {
    snapshot.query(query, &QueryOptions::default()).ok()
}

/// Reads rows of a group and a number. A link gets the name of its record.
fn groups(snapshot: &Snapshot, query: &str, link: Option<&str>) -> Option<Vec<(String, f64)>> {
    let rows = run(snapshot, query)?.rows;
    let named = rows.iter().map(|row| {
        let name = match (&row[0], link) {
            (Value::Int(id), Some(target)) => {
                // Two customers can have the same name.
                format!("{} ({id})", record_name(snapshot, target, *id))
            }
            (value, _) => grid::text(value, zone(snapshot)),
        };
        (name, row[1].as_f64().unwrap_or_default())
    });
    Some(named.collect())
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
            sentence(name),
            percent(value / total)
        );
    }
    format!("{} is first, with {}", sentence(name), short(*value))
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

fn time(snapshot: &Snapshot, name: &str, field: &str, query: &str) -> Option<Time> {
    let points: Vec<(i64, f64)> = groups(snapshot, query, None)?
        .iter()
        .filter_map(|(month, value)| Some((parse_month(month)?, *value)))
        .collect();
    let first = points.iter().map(|p| p.0).min()?;
    let last = points.iter().map(|p| p.0).max()?;
    // More months than this do not fit on a screen, for example with one wrong year.
    if !(2..1200).contains(&(last - first)) {
        return None;
    }
    // A month without records has the value 0, and not no value.
    let mut values = vec![0.0; (last - first + 1) as usize];
    for (month, value) in points {
        values[(month - first) as usize] = value;
    }
    let (starts_late, ends_early) = ends(snapshot, name, field)?.2;
    let partial = [starts_late, ends_early];
    Some(Time { first, values, partial })
}

/// The first and the last day.
fn days(snapshot: &Snapshot, name: &str, field: &str) -> Option<(Date, Date)> {
    let ends = run(snapshot, &format!("{name} | agg a = min({field}), b = max({field})"))?;
    let day = |i: usize| match ends.rows.first()?.get(i)? {
        Value::Date(date) => Some(*date),
        Value::Timestamp(time) => Some(zone(snapshot).date(*time)),
        _ => None,
    };
    Some((day(0)?, day(1)?))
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

fn histogram(result: &QueryResult) -> Option<Kind> {
    let mut values: Vec<f64> = result.rows.iter().filter_map(|row| row[0].as_f64()).collect();
    values.retain(|v| v.is_finite());
    values.sort_by(f64::total_cmp);
    let (start, end) = (*values.first()?, *values.last()?);
    if start >= end {
        return None;
    }
    let mut step = (end - start) / BINS as f64;
    if values.iter().all(|v| v.fract() == 0.0) {
        // A step with a part of a whole number would leave gaps between the bars.
        step = ((end - start + 1.0) / BINS as f64).ceil();
    }
    let middle = (values[values.len() / 4], values[values.len() * 3 / 4]);
    let mut counts = vec![0; BINS];
    for value in values {
        counts[(((value - start) / step) as usize).min(BINS - 1)] += 1;
    }
    // An id has the same number of records in each step, and that is no answer.
    let full = counts.iter().filter(|count| **count > 0);
    let (least, most) = full.fold((u32::MAX, 0), |(a, b), c| (a.min(*c), b.max(*c)));
    if f64::from(most) < f64::from(least) * LEAST_SPREAD {
        return None;
    }
    let used = counts.iter().rposition(|count| *count > 0)? + 1;
    counts.truncate(used);
    Some(Kind::Histogram { start, step, counts, middle })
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
    let count = snapshot.count(schema).unwrap_or_default();
    let mut facts = vec![Fact {
        name: "Records".into(),
        value: with_separators(&count.to_string()),
        note: format!("in {}", schema.name),
    }];
    if let Measure::Sum(field) = measure
        && let Some(result) = run(
            snapshot,
            &format!("{} | where {field} != null | select {field} | sort {field}", schema.name),
        )
    {
        let values: Vec<f64> = result.rows.iter().filter_map(|r| r[0].as_f64()).collect();
        if !values.is_empty() {
            let sum: f64 = values.iter().sum();
            let average = sum / values.len() as f64;
            facts.push(Fact {
                name: format!("Sum of {field}"),
                value: short(sum),
                note: exact(sum),
            });
            facts.push(Fact {
                name: format!("Typical {field}"),
                value: short(median(&values)),
                note: format!("average {}", short(average)),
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
        // Short, because five of these stand in one line.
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
    fn the_median_is_the_middle() {
        assert_eq!(median(&[1.0, 2.0, 9.0]), 2.0);
        assert_eq!(median(&[1.0, 2.0, 4.0, 9.0]), 3.0);
    }

    #[test]
    fn a_share_needs_positive_values() {
        let bars = |b: f64| vec![("paid".to_owned(), 30.0), ("open".to_owned(), b)];
        assert_eq!(lead(&bars(10.0), 40.0), "Paid is first, with 75% of the total");
        assert_eq!(lead(&bars(-10.0), 20.0), "Paid is first, with 30");
    }
}
