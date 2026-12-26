//! Charts that answer why and how, and not only how much: the cause of the last change, the share of
//! the largest, and the days of the week.

use lobster_core::{Collection, Date, Value};

use crate::charts::{
    Chart, Kind, LEAST_SPREAD, MAX_GROUPS, Measure, TOP, Time, agg, fits, or_empty, percent, plain,
    run, sentence,
};
use crate::data::Snapshot;
use crate::grid::{self, zone};
use crate::scale::{month_name, parse_month, short};

/// A smaller change of a month needs no cause.
const LEAST_CHANGE: f64 = 0.03;
/// More queries make the page slow.
const MAX_PATHS: usize = 6;
const DAYS: [&str; 7] =
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The change of each group between two months.
struct Split {
    /// The name, the value before and the value after.
    groups: Vec<(String, f64, f64)>,
}

impl Split {
    fn net(&self) -> f64 {
        self.groups.iter().map(|(_, before, after)| after - before).sum()
    }

    /// The largest difference between the change of a group and the change that it would have if
    /// all groups changed by the same part. The split with the highest one explains the most.
    fn surprise(&self) -> f64 {
        let before: f64 = self.groups.iter().map(|g| g.1).sum();
        let rate = self.net() / before;
        let own = |(_, b, a): &(String, f64, f64)| (a - b - b * rate).abs();
        self.groups.iter().map(own).fold(0.0, f64::max)
    }
}

/// Which groups made the change between the last two complete months.
pub fn causes(
    snapshot: &Snapshot,
    schema: &Collection,
    date: &str,
    time: &Time,
    measure: &Measure,
    paths: &[String],
) -> Option<Chart> {
    let (before, after) = time.last_two()?;
    let (from, to) = (time.values[before], time.values[after]);
    if from <= 0.0 || ((to - from) / from).abs() < LEAST_CHANGE {
        return None;
    }
    let months = [before, after].map(|i| time.first + i as i64);
    let text = months.map(|m| format!("{:04}-{:02}", m.div_euclid(12), m.rem_euclid(12) + 1));
    let splits = paths.iter().take(MAX_PATHS).filter_map(|path| {
        let query = format!(
            "{} | where month({date}) >= \"{}\" and month({date}) <= \"{}\" | \
             group m = month({date}), c = {path} | {}",
            schema.name,
            text[0],
            text[1],
            agg(measure)
        );
        let split = split(snapshot, &query, months[1])?;
        Some((path, query, split))
    });
    let (path, query, split) = splits.max_by(|a, b| a.2.surprise().total_cmp(&b.2.surprise()))?;
    let net = split.net();
    let mut bars: Vec<(String, f64)> =
        split.groups.into_iter().map(|(name, before, after)| (name, after - before)).collect();
    // The groups with the direction of the change come first.
    bars.sort_by(|a, b| (b.1 * net.signum()).total_cmp(&(a.1 * net.signum())));
    let title = cause(&bars, net, &month_name(months[1]));
    if bars.len() > TOP {
        // Both ends say something, and the small changes between them do not.
        bars.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        bars.truncate(TOP);
        bars.sort_by(|a, b| (b.1 * net.signum()).total_cmp(&(a.1 * net.signum())));
    }
    let change = format!(
        "Change of {} from {} to {}",
        measure.name().to_lowercase(),
        month_name(months[0]),
        month_name(months[1])
    );
    let axes = (plain(path), change);
    let what = format!("{}, by {}", axes.1, axes.0);
    Some(Chart { title, what, query, axes, kind: Kind::Changes { bars, net }, plot: None })
}

fn split(snapshot: &Snapshot, query: &str, last: i64) -> Option<Split> {
    let mut groups: Vec<(String, f64, f64)> = Vec::new();
    for row in run(snapshot, query)?.rows {
        let month = parse_month(&grid::text(&row[0], zone(snapshot)))?;
        let name = grid::text(&row[1], zone(snapshot));
        let value = row[2].as_f64().unwrap_or_default();
        let at = groups.iter().position(|g| g.0 == name).unwrap_or_else(|| {
            groups.push((name, 0.0, 0.0));
            groups.len() - 1
        });
        if groups.len() > MAX_GROUPS {
            return None;
        }
        let group = &mut groups[at];
        if month == last { group.2 += value } else { group.1 += value }
    }
    let has_sum = fits(groups.iter().flat_map(|(_, before, after)| [*before, *after]));
    (groups.len() > 1 && has_sum).then_some(Split { groups })
}

/// The first group in words. `bars` starts with the largest change in the direction of `net`.
fn cause(bars: &[(String, f64)], net: f64, month: &str) -> String {
    let Some((name, change)) = bars.first() else { return String::new() };
    let name = sentence(&or_empty(name));
    let word = if net > 0.0 { "rise" } else { "fall" };
    let part = change / net;
    if part <= 1.0 {
        return format!("{name} made {} of the {word} in {month}", percent(part));
    }
    // The other groups went the other way together, so a share above 100% would confuse.
    format!("{name} made the {word} in {month}, against the others")
}

/// How much of the total comes from the largest records of a link.
pub fn share(
    snapshot: &Snapshot,
    schema: &Collection,
    link: &str,
    target: &str,
    measure: &Measure,
) -> Option<Chart> {
    let query = format!(
        "{} | where {link} != null | group {link} | {} | sort -n",
        schema.name,
        agg(measure)
    );
    let rows = run(snapshot, &query)?.rows;
    let values: Vec<f64> = rows.iter().filter_map(|row| row[1].as_f64()).collect();
    let points = curve(&values)?;
    let fifth = at_part(&points, 0.2);
    if fifth < 0.3 {
        return None;
    }
    let target = plain(target);
    Some(Chart {
        title: format!("The top 20% of {target} make {} of the total", percent(fifth)),
        what: format!("Share of {}, from the largest of the {target}", lower(measure)),
        query,
        axes: (
            format!("part of the {target} in percent"),
            format!("part of {} in percent", lower(measure)),
        ),
        kind: Kind::Share { points, of: target },
        plot: None,
    })
}

fn lower(measure: &Measure) -> String {
    match measure {
        Measure::Count => "the number of records".into(),
        other => format!("the {}", other.name().to_lowercase()),
    }
}

/// The part of the total after each part of the records. `values` go from high to low.
fn curve(values: &[f64]) -> Option<Vec<(f64, f64)>> {
    const LEAST: usize = 20;
    const MOST: usize = 240;
    let total: f64 = values.iter().sum();
    if values.len() < LEAST || !total.is_finite() || total <= 0.0 || values.iter().any(|v| *v < 0.0)
    {
        return None;
    }
    let count = values.len();
    let every = count.div_ceil(MOST);
    let mut sum = 0.0;
    let mut points = vec![(0.0, 0.0)];
    for (i, value) in values.iter().enumerate() {
        sum += value;
        if (i + 1) % every == 0 || i + 1 == count {
            points.push(((i + 1) as f64 / count as f64, sum / total));
        }
    }
    Some(points)
}

/// The height of a curve between its points.
pub fn at_part(points: &[(f64, f64)], part: f64) -> f64 {
    let after = points.partition_point(|p| p.0 < part).clamp(1, points.len() - 1);
    let (a, b) = (points[after - 1], points[after]);
    a.1 + (b.1 - a.1) * ((part - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
}

/// The mean of each day of the week. A day without records counts as zero.
pub fn weekdays(
    snapshot: &Snapshot,
    schema: &Collection,
    date: &str,
    (first, last): (Date, Date),
    measure: &Measure,
) -> Option<Chart> {
    let query = format!(
        "{} | where {date} != null | group d = weekday({date}) | {} | sort d",
        schema.name,
        agg(measure)
    );
    let counts = days_between(first, last)?;
    let mut bars = DAYS.map(|name| (name.to_owned(), 0.0));
    for row in run(snapshot, &query)?.rows {
        let Value::Int(day) = row[0] else { return None };
        let day = usize::try_from(day - 1).ok().filter(|day| *day < 7)?;
        bars[day].1 = row[1].as_f64()? / f64::from(counts[day]);
    }
    let (low, high) = bars.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v.1), b.max(v.1)));
    let sums = bars.iter().zip(counts).map(|(bar, count)| bar.1 * f64::from(count));
    if low < 0.0 || high <= low * LEAST_SPREAD || !fits(sums) {
        return None;
    }
    let days = f64::from(counts.iter().sum::<u32>());
    let total: f64 = bars.iter().zip(counts).map(|(b, count)| b.1 * f64::from(count)).sum();
    let (answer, title) = unusual_day(&bars, total / days);
    let axes = (format!("weekday of {}", plain(date)), format!("{} on a mean day", measure.name()));
    Some(Chart {
        title,
        what: format!("{}, by {}", axes.1, axes.0),
        query,
        axes,
        kind: Kind::Columns { bars: bars.to_vec(), answer },
        plot: None,
    })
}

/// The day that is the farthest from the mean. Six equal days and a quiet Sunday have no strongest
/// day.
fn unusual_day(bars: &[(String, f64)], mean: f64) -> (usize, String) {
    let part = |i: usize| bars[i].1 / mean - 1.0;
    let day = (0..bars.len()).max_by(|a, b| part(*a).abs().total_cmp(&part(*b).abs()));
    let day = day.unwrap_or_default();
    let (word, side) = if part(day) > 0.0 { ("strongest", "above") } else { ("weakest", "below") };
    let part = percent(part(day).abs());
    (day, format!("{} is the {word} day, {part} {side} the mean", bars[day].0))
}

/// How many times each day of the week occurs. A short time says nothing about a week.
fn days_between(first: Date, last: Date) -> Option<[u32; 7]> {
    const LEAST: i32 = 8 * 7;
    let days = last.days() - first.days() + 1;
    if days < LEAST {
        return None;
    }
    let mut counts = [(days / 7) as u32; 7];
    for i in 0..days % 7 {
        counts[(first.weekday() as usize - 1 + i as usize) % 7] += 1;
    }
    Some(counts)
}

/// The change from the same month one year before, for the last complete month.
pub fn year_before(time: &Time) -> Option<(usize, f64)> {
    let (_, now) = time.last_two()?;
    let before = now.checked_sub(12).filter(|i| time.full().contains(i))?;
    (time.values[before] > 0.0).then(|| (before, time.values[now] / time.values[before] - 1.0))
}

/// A change with its sign: `+12%`.
pub fn signed(part: f64) -> String {
    format!("{}{}", if part >= 0.0 { "+" } else { "" }, percent(part))
}

/// A number with its sign: `+12k`.
pub fn signed_number(value: f64) -> String {
    // The digits after the point of a large change are noise.
    let value = if value.abs() >= 100.0 { value.round() } else { value };
    format!("{}{}", if value > 0.0 { "+" } else { "" }, short(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(groups: &[(&str, f64, f64)]) -> Split {
        Split { groups: groups.iter().map(|(n, b, a)| ((*n).to_owned(), *b, *a)).collect() }
    }

    #[test]
    fn the_cause_is_the_split_that_is_not_even() {
        let even = split(&[("a", 100.0, 150.0), ("b", 20.0, 30.0)]);
        let uneven = split(&[("x", 60.0, 60.0), ("y", 60.0, 120.0)]);
        assert_eq!(even.net(), uneven.net());
        assert!(even.surprise() < 1e-9);
        assert_eq!(uneven.surprise(), 30.0);
    }

    #[test]
    fn a_cause_never_has_more_than_all_of_the_change() {
        let bars = |a: f64, b: f64| vec![("us".to_owned(), a), ("uk".to_owned(), b)];
        assert_eq!(
            cause(&bars(30.0, 10.0), 40.0, "May 2026"),
            "Us made 75% of the rise in May 2026"
        );
        assert_eq!(
            cause(&bars(-30.0, -10.0), -40.0, "May 2026"),
            "Us made 75% of the fall in May 2026"
        );
        assert_eq!(
            cause(&bars(50.0, -10.0), 40.0, "May 2026"),
            "Us made the rise in May 2026, against the others"
        );
    }

    #[test]
    fn the_curve_gives_the_share_of_the_largest() {
        // 4 of 20 have 10, and 16 have 2.5: the top 20% make half.
        let mut values = vec![10.0; 4];
        values.extend([2.5; 16]);
        let points = curve(&values).unwrap();
        assert!((at_part(&points, 0.2) - 0.5).abs() < 1e-9);
        assert_eq!(at_part(&points, 1.0), 1.0);
        assert_eq!(at_part(&points, 0.0), 0.0);
        assert!(curve(&[1.0; 19]).is_none());
        values[19] = -1.0;
        assert!(curve(&values).is_none());
    }

    #[test]
    fn the_day_of_the_title_is_the_unusual_one() {
        let week = |values: [f64; 7]| -> Vec<(String, f64)> {
            DAYS.iter().zip(values).map(|(name, v)| ((*name).to_owned(), v)).collect()
        };
        let quiet = week([11.0, 10.0, 10.0, 10.0, 10.0, 10.0, 2.0]);
        assert_eq!(
            unusual_day(&quiet, 9.0),
            (6, "Sunday is the weakest day, 78% below the mean".into())
        );
        let busy = week([10.0, 10.0, 10.0, 10.0, 10.0, 24.0, 10.0]);
        assert_eq!(
            unusual_day(&busy, 12.0),
            (5, "Saturday is the strongest day, 100% above the mean".into())
        );
    }

    #[test]
    fn each_weekday_is_counted() {
        // The day 20605 is Monday, 2026-06-01. 58 days are 8 weeks, a Monday and a Tuesday.
        let day = |later: i64| Date::from_days(20_605 + later).unwrap();
        let counts = days_between(day(0), day(57)).unwrap();
        assert_eq!(counts, [9, 9, 8, 8, 8, 8, 8]);
        assert!(days_between(day(0), day(29)).is_none());
    }

    #[test]
    fn the_year_before_needs_a_complete_month() {
        let mut time = Time { first: 24_300, values: vec![10.0; 14], partial: [false, true] };
        time.values[12] = 15.0;
        assert_eq!(year_before(&time), Some((0, 0.5)));
        time.partial[0] = true;
        assert_eq!(year_before(&time), None);
    }
}
