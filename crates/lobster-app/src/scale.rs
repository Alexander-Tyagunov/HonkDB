//! Round numbers and dates for axes, and numbers as text.

use lobster_core::Date;

use crate::grid::with_separators;

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A place on an axis and its text.
pub struct Tick {
    pub at: f64,
    pub text: String,
}

/// A number with all its digits, up to two after the point.
pub fn exact(value: f64) -> String {
    let text = if value.fract() == 0.0 { format!("{value:.0}") } else { format!("{value:.2}") };
    with_separators(&text)
}

/// A number for an axis: `1.8M`.
pub fn short(value: f64) -> String {
    let size = value.abs();
    let units = [(1e9, 1e9, "B"), (1e6, 1e6, "M"), (1e4, 1e3, "k")];
    match units.into_iter().find(|(from, ..)| size >= *from) {
        Some((_, unit, name)) => {
            // Three digits, so that 1.06M and 1.02M do not look the same.
            let part = value / unit;
            let digits = if part.abs() < 9.995 { 2 } else { usize::from(part.abs() < 99.95) };
            let text = format!("{part:.digits$}");
            let is_round = !text.contains('.');
            let text =
                if is_round { &text } else { text.trim_end_matches('0').trim_end_matches('.') };
            format!("{text}{name}")
        }
        None => exact(value),
    }
}

/// A distance of 1, 2 or 5 times a power of ten that gives at most `count` steps.
pub fn round_step(size: f64, count: usize) -> f64 {
    let rough = size / count.max(1) as f64;
    let power = 10_f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().find(|s| s * power >= rough * 0.999);
    step.unwrap_or(10.0) * power
}

/// Round numbers from `min` to `max`.
pub fn numbers(min: f64, max: f64, count: usize) -> Vec<Tick> {
    if max <= min || !(max - min).is_finite() {
        return vec![Tick { at: min, text: short(min) }];
    }
    let step = round_step(max - min, count);
    let first = (min / step - 1e-9).ceil() as i64;
    let last = (max / step + 1e-9).floor() as i64;
    let tick = |i: i64| {
        let at = i as f64 * step;
        Tick { at, text: short(at) }
    };
    (first..=last).map(tick).collect()
}

/// The number of months since the year 0.
pub fn month_of(date: Date) -> i64 {
    let (year, month, _) = date.parts();
    i64::from(year) * 12 + i64::from(month) - 1
}

/// The name of a month: `Mar 2025`.
pub fn month_name(month: i64) -> String {
    format!("{} {}", month_short(month), month.div_euclid(12))
}

/// The name of a month without the year.
pub fn month_short(month: i64) -> &'static str {
    MONTHS[month.rem_euclid(12) as usize]
}

/// Reads the text of `month()`, for example `2025-03`.
pub fn parse_month(text: &str) -> Option<i64> {
    let (year, month) = text.rsplit_once('-')?;
    let month: i64 = month.parse().ok()?;
    (1..=12).contains(&month).then_some(year.parse::<i64>().ok()? * 12 + month - 1)
}

/// The first of the steps, in months, that gives at most `count` marks.
pub fn month_step(months: i64, count: usize) -> i64 {
    const STEPS: [i64; 8] = [1, 2, 3, 6, 12, 24, 60, 120];
    let fits = |step: &i64| months / step < count.max(1) as i64;
    STEPS.into_iter().find(fits).unwrap_or(months / count.max(1) as i64 / 12 * 12 + 12)
}

/// The starts of months or years from `min` to `max`, which are days.
pub fn dates(min: f64, max: f64, count: usize) -> Vec<Tick> {
    let day = |days: f64| Date::from_days(days as i64);
    let (Some(first), Some(last)) = (day(min), day(max)) else { return Vec::new() };
    let months = month_of(last) - month_of(first);
    if months < 2 {
        let name = |days: f64| {
            let (_, month, day) = day(days)?.parts();
            Some(format!("{} {day}", MONTHS[month as usize - 1]))
        };
        let step = round_step((max - min).max(1.0), count).max(1.0).ceil();
        let at = |i: i64| min + i as f64 * step;
        let count = ((max - min) / step) as i64;
        return (0..=count).filter_map(|i| Some(Tick { at: at(i), text: name(at(i))? })).collect();
    }
    let step = month_step(months, count);
    let mut ticks = Vec::new();
    let mut start = f64::from(first.days()) - f64::from(first.parts().2 - 1);
    while start <= max {
        let Some(date) = day(start) else { break };
        let month = month_of(date);
        if start >= min && month % step == 0 {
            let text = if step >= 12 { (month / 12).to_string() } else { month_name(month) };
            ticks.push(Tick { at: start, text });
        }
        // 32 days later is always the next month.
        let Some(next) = day(start + 32.0) else { break };
        start = f64::from(next.days()) - f64::from(next.parts().2 - 1);
    }
    ticks
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]
    use super::*;

    fn texts(ticks: &[Tick]) -> Vec<&str> {
        ticks.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn numbers_are_round() {
        assert_eq!(texts(&numbers(0.0, 930.0, 5)), ["0", "200", "400", "600", "800"]);
        assert_eq!(texts(&numbers(-3.0, 4.0, 4)), ["-2", "0", "2", "4"]);
        assert_eq!(texts(&numbers(5.0, 5.0, 4)), ["5"]);
    }

    #[test]
    fn dates_are_starts_of_months() {
        let day = |y, m, d| {
            let mut days = 0;
            while Date::from_days(days).unwrap().parts() != (y, m, d) {
                days += 1;
            }
            days as f64
        };
        let (from, to) = (day(1970, 2, 10), day(1970, 8, 20));
        assert_eq!(texts(&dates(from, to, 3)), ["Apr 1970", "Jul 1970"]);
        assert_eq!(parse_month("2025-03").map(month_name).unwrap(), "Mar 2025");
        assert_eq!(parse_month("2025-13"), None);
    }
}
