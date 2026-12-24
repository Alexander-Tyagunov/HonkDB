//! Reads numbers and dates as people and other programs write them.

use std::fmt;
use std::ops::RangeInclusive;
use std::str::FromStr;

use lobster_core::Date;

/// The order of the parts of a date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateOrder {
    /// `31.12.2026`, in most countries.
    DayFirst,
    /// `12/31/2026`, in the United States.
    MonthFirst,
    /// `2026-12-31`.
    YearFirst,
}

impl fmt::Display for DateOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DayFirst => "day.month.year",
            Self::MonthFirst => "month/day/year",
            Self::YearFirst => "year-month-day",
        })
    }
}

impl FromStr for DateOrder {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        // Any separator is good: `day/month/year` and `d.m.y` mean the same.
        let parts = text.split(|c: char| !c.is_alphabetic());
        let first: String = parts.filter_map(|part| part.chars().next()).collect();
        Ok(match first.to_lowercase().as_str() {
            "dmy" => Self::DayFirst,
            "mdy" => Self::MonthFirst,
            "ymd" => Self::YearFirst,
            _ => return Err(()),
        })
    }
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Reads a date, and a time when there is one. The result is `2026-12-31` or
/// `2026-12-31T18:30:00`.
pub fn read_date(text: &str, order: DateOrder) -> Option<String> {
    let text = text.trim();
    // A time starts after a space or a `T`, and has a colon.
    let (date, time) = match text.find(':') {
        Some(colon) => {
            let start = text[..colon].rfind([' ', 'T', 't'])?;
            (text[..start].trim_end(), Some(text[start + 1..].trim()))
        }
        None => (text, None),
    };
    let mut parts = date.split(['.', '/', '-', ' ', ',']).filter(|part| !part.is_empty());
    let parts = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => [a, b, c],
        _ => return None,
    };
    let named = parts.iter().position(|part| part.starts_with(char::is_alphabetic));
    let [day, month, year] = match (named, order) {
        // A name shows the month in any order: `24 Dec 2026` and `Dec 24, 2026`.
        (Some(0), _) => [parts[1], parts[0], parts[2]],
        (Some(1), _) if parts[0].len() == 4 => [parts[2], parts[1], parts[0]],
        (Some(1), _) => parts,
        (Some(_), _) => return None,
        (None, DateOrder::DayFirst) => parts,
        (None, DateOrder::MonthFirst) => [parts[1], parts[0], parts[2]],
        (None, DateOrder::YearFirst) => [parts[2], parts[1], parts[0]],
    };
    let month = if named.is_some() {
        let month = month.to_lowercase();
        let found = MONTHS.iter().position(|name| month.len() >= 3 && name.starts_with(&month));
        found? as u32 + 1
    } else {
        digits(month, 1..=2)?
    };
    let day = digits(day, 1..=2)?;
    let year = match digits(year, 2..=4)? {
        // As in Excel: 29 is 2029, and 30 is 1930.
        short if year.len() == 2 && short < 30 => 2000 + short,
        short if year.len() == 2 => 1900 + short,
        full if year.len() == 4 => full,
        _ => return None,
    };
    let date = format!("{year:04}-{month:02}-{day:02}");
    date.parse::<Date>().ok()?;
    match time {
        Some(time) => Some(format!("{date}T{}", read_time(time)?)),
        None => Some(date),
    }
}

/// Reads `6:30 PM` or `18:30:05`.
fn read_time(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let (clock, shift) = if let Some(clock) = lower.strip_suffix("am") {
        (clock.trim_end(), Some(0))
    } else if let Some(clock) = lower.strip_suffix("pm") {
        (clock.trim_end(), Some(12))
    } else {
        (lower.as_str(), None)
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (hour, minute, second) = match parts[..] {
        [hour, minute] => (hour, minute, "00"),
        [hour, minute, second] => (hour, minute, second),
        _ => return None,
    };
    let mut hour = digits(hour, 1..=2)?;
    if let Some(shift) = shift {
        hour = (1..=12).contains(&hour).then_some(hour % 12 + shift)?;
    }
    let (minute, second) = (digits(minute, 2..=2)?, digits(second, 2..=2)?);
    let is_time = hour < 24 && minute < 60 && second < 60;
    is_time.then(|| format!("{hour:02}:{minute:02}:{second:02}"))
}

fn digits(text: &str, len: RangeInclusive<usize>) -> Option<u32> {
    let is_number = len.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| is_number)
}

/// Reads a number such as `$1,234.50`, `(12.00)` or, with a decimal comma, `1.234,50 €`. The number
/// has only digits, a sign and a point. The second text is the currency.
///
/// Another unit is an error, because `5 kg` and `5 g` are not the same number.
pub fn read_number(text: &str, has_comma: bool) -> Option<(String, String)> {
    let mut text = text.trim();
    let mut signs = 0;
    // Accountants write a negative number in parentheses.
    if let Some(inner) = text.strip_prefix('(').and_then(|text| text.strip_suffix(')')) {
        (text, signs) = (inner.trim(), 1);
    }
    let mut unit = "";
    // The sign can be before or after the currency.
    for _ in 0..2 {
        let is_start = |c: char| c.is_ascii_digit() || matches!(c, '-' | '\u{2212}' | '.' | ',');
        let start = text.find(is_start)?;
        if start > 0 {
            if !unit.is_empty() {
                return None;
            }
            (unit, text) = (text[..start].trim(), &text[start..]);
        }
        if let Some(rest) = text.strip_prefix(['-', '\u{2212}']) {
            (text, signs) = (rest.trim_start(), signs + 1);
        }
    }
    let end = text.rfind(|c: char| c.is_ascii_digit()).map_or(0, |end| end + 1);
    let after = text[end..].trim_start_matches('.').trim();
    if !after.is_empty() {
        if after == "-" {
            signs += 1;
        } else if unit.is_empty() {
            unit = after;
        } else {
            return None;
        }
        text = &text[..end];
    }
    if signs > 1 || !(unit.is_empty() || is_currency(unit)) {
        return None;
    }
    let (point, comma) = if has_comma { (',', '.') } else { ('.', ',') };
    let (whole, fraction) = text.split_once(point).unwrap_or((text, ""));
    let is_group = |c: char| c.is_whitespace() || c == '\'' || c == comma;
    let groups: Vec<&str> = whole.split(is_group).collect();
    let is_digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    // `1,5` is not a number with groups, so a wrong decimal sign gives an error and not 15.
    let has_good_groups = match &groups[..] {
        [_] => !(whole.is_empty() && fraction.is_empty()),
        [first, more @ ..] => {
            (1..=3).contains(&first.len()) && more.iter().all(|group| group.len() == 3)
        }
        [] => false,
    };
    if !has_good_groups || !groups.iter().all(|group| is_digits(group)) || !is_digits(fraction) {
        return None;
    }
    let whole = groups.concat();
    let whole = whole.trim_start_matches('0');
    let sign = if signs == 1 { "-" } else { "" };
    let whole = if whole.is_empty() { "0" } else { whole };
    let point = if fraction.is_empty() { "" } else { "." };
    Some((format!("{sign}{whole}{point}{fraction}"), unit.to_owned()))
}

/// A sign such as `$`, a code such as `USD`, or a short name.
fn is_currency(text: &str) -> bool {
    const SHORT: [&str; 9] = ["kr", "zł", "Kč", "Ft", "lei", "Fr", "R$", "US$", "Rs"];
    let is_sign = |c: char| "$€£¥₹₽₩₺₴₪฿₫₱₦".contains(c);
    let is_code = text.len() == 3 && text.bytes().all(|b| b.is_ascii_uppercase());
    is_code || SHORT.contains(&text) || text.chars().count() == 1 && text.chars().all(is_sign)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failure must stop the test")]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_value() {
        for (text, has_comma, number) in [
            ("$1,234.50", false, "1234.50"),
            ("1.234,50 €", true, "1234.50"),
            ("1 234 567", false, "1234567"),
            ("(12.00)", false, "-12.00"),
            ("-$5", false, "-5"),
            ("$ -5", false, "-5"),
            ("5-", false, "-5"),
            ("USD 0.5", false, "0.5"),
            (".5", false, "0.5"),
            ("007", false, "7"),
            ("12,50 kr", true, "12.50"),
            ("CHF 1'000.00", false, "1000.00"),
        ] {
            let read = read_number(text, has_comma).map(|(number, _)| number);
            assert_eq!(read.as_deref(), Some(number), "{text}");
        }
    }

    #[test]
    fn a_text_that_can_mean_two_numbers_is_an_error() {
        for (text, has_comma) in [
            ("1,5", false),
            ("1.5", true),
            ("12,34,567", false),
            ("1.2.3", false),
            ("", false),
            ("$", false),
            ("n/a", false),
            ("5%", false),
            ("(-5)", false),
            ("--5", false),
            ("3 4", false),
            ("5 kg", false),
            ("A 5", false),
            ("$5 USD", false),
            ("€", false),
        ] {
            assert_eq!(read_number(text, has_comma), None, "{text}");
        }
    }

    #[test]
    fn dates_in_three_orders() {
        use DateOrder::{DayFirst, MonthFirst, YearFirst};
        for (text, order, date) in [
            ("31.12.2026", DayFirst, "2026-12-31"),
            ("1/2/26", DayFirst, "2026-02-01"),
            ("1/2/26", MonthFirst, "2026-01-02"),
            ("2026/3/4", YearFirst, "2026-03-04"),
            ("24 Dec 2026", MonthFirst, "2026-12-24"),
            ("December 24, 2026", DayFirst, "2026-12-24"),
            ("24-Dec-26", DayFirst, "2026-12-24"),
            ("12/31/1999 6:05 PM", MonthFirst, "1999-12-31T18:05:00"),
            ("31.12.2026, 00:30", DayFirst, "2026-12-31T00:30:00"),
            ("1/1/2026 12:00 AM", MonthFirst, "2026-01-01T00:00:00"),
        ] {
            assert_eq!(read_date(text, order).as_deref(), Some(date), "{text}");
        }
        for text in
            ["31.02.2026", "12/31/2026", "1.2", "1.2.3.4", "1.2.20266", "1.1.2026 25:00", "é:", ""]
        {
            assert_eq!(read_date(text, DayFirst), None, "{text}");
        }
        assert_eq!("d/m/y".parse(), Ok(DayFirst));
        assert_eq!("day.year".parse::<DateOrder>(), Err(()));
    }
}
