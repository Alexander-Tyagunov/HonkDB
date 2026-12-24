//! Dates for axes. The numbers are in `lobster-plot`, so that a file shows the same text.

use lobster_core::Date;
pub use lobster_plot::scale::{Tick, exact, numbers, round_step, short};

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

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
