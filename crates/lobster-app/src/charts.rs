//! The queries of the charts, and the answer that each chart gives in words.

use lobster_core::{Collection, Date, QueryOptions, QueryResult, Snapshot, Type, Value};

use crate::grid::{self, record_name, with_separators};
use crate::scale::{month_name, month_of, parse_month, short};

/// A category with more values than this does not fit in a chart.
const MAX_GROUPS: usize = 40;
const TOP: usize = 8;
const BINS: usize = 32;
/// The months in a table of months and categories.
const HEAT_MONTHS: usize = 18;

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
    /// The number of records in each step from `start`.
    Histogram { start: f64, step: f64, counts: Vec<u32>, median: f64 },
    /// A value for each name (row) and month (column).
    Heat { names: Vec<String>, first: i64, rows: Vec<Vec<f64>> },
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

    fn agg(&self) -> String {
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
    let is_date = |ty: &Type| matches!(ty, Type::Date | Type::Timestamp);
    for field in schema.fields.iter().filter(|f| is_date(&f.ty)) {
        let query =
            format!("{name} | where {0} != null | group t = month({0}) | {agg}", field.name);
        let Some(time) = time(snapshot, name, &field.name, &query) else { continue };
        charts.push(Chart {
            title: time.answer(),
            what: format!("{what} by month of {}", field.name),
            query,
            kind: Kind::Time(time),
        });
    }
    let total = run(snapshot, &format!("{name} | {agg}"))
        .and_then(|r| r.rows.first()?.first()?.as_f64())
        .unwrap_or_default();
    let mut first_category = None;
    for path in categories(snapshot, schema) {
        let query = format!("{name} | group {path} | {agg} | sort -n");
        if let Some(mut bars) = groups(snapshot, &query, None)
            && bars.len() <= MAX_GROUPS
            && bars.iter().filter(|(label, _)| !label.is_empty()).count() > 1
        {
            bars.truncate(TOP);
            first_category.get_or_insert_with(|| path.clone());
            let title = lead(&bars, total);
            let what = format!("{what} by {path}");
            charts.push(Chart { title, what, query, kind: Kind::Bars { bars, total } });
        }
    }
    for field in &schema.fields {
        let Type::Link(target) = &field.ty else { continue };
        let query = format!("{name} | group {} | {agg} | sort -n | take {TOP}", field.name);
        if let Some(bars) = groups(snapshot, &query, Some(target))
            && bars.len() > 1
        {
            let title = lead(&bars, total);
            let what = format!("{what} by {}, top {TOP}", field.name);
            charts.push(Chart { title, what, query, kind: Kind::Bars { bars, total } });
        }
    }
    let date = schema.fields.iter().find(|f| is_date(&f.ty));
    if let (Some(date), Some(category)) = (date, first_category) {
        charts.extend(heat(snapshot, name, &date.name, &category, measure));
    }
    for field in schema.fields.iter().filter(|f| grid::is_number(&f.ty)) {
        let query = format!("{name} | select {}", field.name);
        if let Some(kind) = run(snapshot, &query).and_then(|result| histogram(&result))
            && let Kind::Histogram { median, .. } = kind
        {
            let title = format!("Half of the records are below {}", short(median));
            let what = format!("Records by {}", field.name);
            charts.push(Chart { title, what, query, kind });
        }
    }
    Page { facts: facts(snapshot, schema, measure, &charts), charts }
}

/// The fields with text or a boolean, in the collection and in the records that it links to.
pub fn categories(snapshot: &Snapshot, schema: &Collection) -> Vec<String> {
    let is_category = |ty: &Type| matches!(ty, Type::String | Type::Bool);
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

fn run(snapshot: &Snapshot, query: &str) -> Option<QueryResult> {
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
            (value, _) => grid::text(value),
        };
        (name, row[1].as_f64().unwrap_or_default())
    });
    Some(named.collect())
}

/// The share of the first bar in words.
fn lead(bars: &[(String, f64)], total: f64) -> String {
    let Some((name, value)) = bars.first() else { return String::new() };
    let name = or_empty(name);
    // A share has no meaning when some values are negative.
    if total > 0.0 && *value > 0.0 && bars.iter().all(|(_, v)| *v >= 0.0) {
        return format!("{name} is first, with {} of the total", percent(value / total));
    }
    format!("{name} is first, with {}", short(*value))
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
    let ends = run(snapshot, &format!("{name} | agg a = min({field}), b = max({field})"))?;
    let day = |i: usize| match ends.rows.first()?.get(i)? {
        Value::Date(date) => Some(*date),
        Value::Timestamp(time) => Some(time.date()),
        _ => None,
    };
    let starts_late = day(0).is_some_and(|d| d.parts().2 > 3);
    let ends_early = day(1).is_some_and(|d| {
        let later = Date::from_days(i64::from(d.days()) + 3);
        later.is_some_and(|later| month_of(later) == month_of(d))
    });
    Some(Time { first, values, partial: [starts_late, ends_early] })
}

impl Time {
    /// The months with all their days.
    fn full(&self) -> std::ops::Range<usize> {
        usize::from(self.partial[0])..self.values.len() - usize::from(self.partial[1])
    }

    fn answer(&self) -> String {
        let full = self.full();
        let best = full.max_by(|a, b| self.values[*a].total_cmp(&self.values[*b]));
        let best = best.unwrap_or_default();
        let month = month_name(self.first + best as i64);
        format!("{month} was the highest, with {}", short(self.values[best]))
    }
}

fn heat(
    snapshot: &Snapshot,
    name: &str,
    date: &str,
    category: &str,
    measure: &Measure,
) -> Option<Chart> {
    let query = format!(
        "{name} | where {date} != null | group t = month({date}), c = {category} | {}",
        measure.agg()
    );
    let result = run(snapshot, &query)?;
    let cell = |row: &Vec<Value<'static>>| {
        Some((parse_month(&grid::text(&row[0]))?, grid::text(&row[1]), row[2].as_f64()?))
    };
    let cells: Vec<_> = result.rows.iter().filter_map(cell).collect();
    let last = cells.iter().map(|c| c.0).max()?;
    let first = cells.iter().map(|c| c.0).min()?.max(last - HEAT_MONTHS as i64 + 1);
    let mut names: Vec<(String, f64)> = Vec::new();
    for (_, name, value) in cells.iter().filter(|c| c.0 >= first) {
        match names.iter_mut().find(|(n, _)| n == name) {
            Some((_, sum)) => *sum += value,
            None => names.push((name.clone(), *value)),
        }
    }
    names.sort_by(|a, b| b.1.total_cmp(&a.1));
    names.truncate(TOP);
    if names.len() < 2 || last - first < 2 {
        return None;
    }
    let mut rows = vec![vec![0.0; (last - first + 1) as usize]; names.len()];
    for (month, name, value) in cells.iter().filter(|c| c.0 >= first) {
        if let Some(row) = names.iter().position(|(n, _)| n == name) {
            rows[row][(month - first) as usize] = *value;
        }
    }
    Some(Chart {
        title: format!("{category} month by month"),
        what: format!("{} by month of {date} and {category}", measure.name()),
        query,
        kind: Kind::Heat { names: names.into_iter().map(|(n, _)| n).collect(), first, rows },
    })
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
    let median = median(&values);
    let mut counts = vec![0; BINS];
    for value in values {
        counts[(((value - start) / step) as usize).min(BINS - 1)] += 1;
    }
    let used = counts.iter().rposition(|count| *count > 0)? + 1;
    counts.truncate(used);
    Some(Kind::Histogram { start, step, counts, median })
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
                note: with_separators(&format!("{sum:.2}")),
            });
            facts.push(Fact {
                name: format!("Typical {field}"),
                value: short(median(&values)),
                note: format!("median, average {}", short(average)),
            });
        }
    }
    let time = charts.iter().find_map(|c| match &c.kind {
        Kind::Time(time) => Some(time),
        _ => None,
    });
    if let Some(time) = time
        && let full = time.full()
        && full.len() >= 2
    {
        let (now, before) = (time.values[full.end - 1], time.values[full.end - 2]);
        let month = |i: usize| month_name(time.first + i as i64);
        if before > 0.0 {
            let change = now / before - 1.0;
            let sign = if change >= 0.0 { "+" } else { "" };
            facts.push(Fact {
                name: format!("{} against {}", month(full.end - 1), month(full.end - 2)),
                value: format!("{sign}{}", percent(change)),
                note: format!("{} after {}", short(now), short(before)),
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
    fn the_median_is_the_middle() {
        assert_eq!(median(&[1.0, 2.0, 9.0]), 2.0);
        assert_eq!(median(&[1.0, 2.0, 4.0, 9.0]), 3.0);
    }

    #[test]
    fn a_share_needs_positive_values() {
        let bars = |b: f64| vec![("paid".to_owned(), 30.0), ("open".to_owned(), b)];
        assert_eq!(lead(&bars(10.0), 40.0), "paid is first, with 75% of the total");
        assert_eq!(lead(&bars(-10.0), 20.0), "paid is first, with 30");
    }
}
