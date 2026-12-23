//! Calendar dates and UTC timestamps.

use std::fmt;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const MICROS_PER_DAY: i64 = 86_400_000_000;
/// Days from 0001-01-01 and to 9999-12-31, relative to 1970-01-01.
const DAY_RANGE: std::ops::RangeInclusive<i64> = -719_162..=2_932_896;

/// A calendar date, stored as days from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(pub(crate) i32);

/// A point in time in UTC, stored as microseconds from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub(crate) i64);

impl Date {
    /// Makes a date from days after 1970-01-01. The year must be from 1 to 9999.
    pub fn from_days(days: i64) -> Option<Self> {
        DAY_RANGE.contains(&days).then_some(Self(days as i32))
    }

    /// The current date in UTC.
    pub fn today() -> Self {
        Timestamp::now().date()
    }

    /// Returns the days after 1970-01-01.
    pub fn days(self) -> i32 {
        self.0
    }

    /// Moves back by a number of days. Returns `None` outside the years 1 to 9999.
    pub fn minus_days(self, days: i64) -> Option<Self> {
        Self::from_days(i64::from(self.0).checked_sub(days)?)
    }

    /// Returns year, month and day.
    /// This is the `civil_from_days` algorithm of Howard Hinnant.
    pub fn parts(self) -> (i32, u32, u32) {
        let z = i64::from(self.0) + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        (year as i32, month as u32, day as u32)
    }

    fn from_parts(year: i64, month: i64, day: i64) -> Option<Self> {
        let y = if month <= 2 { year - 1 } else { year };
        let era = y.div_euclid(400);
        let year_of_era = y.rem_euclid(400);
        let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let date = Self::from_days(era * 146_097 + day_of_era - 719_468)?;
        // A day such as 31 February comes back as a different date.
        (date.parts() == (year as i32, month as u32, day as u32)).then_some(date)
    }

    pub(crate) fn midnight(self) -> Timestamp {
        Timestamp(i64::from(self.0) * MICROS_PER_DAY)
    }
}

impl Timestamp {
    /// Makes a timestamp from microseconds after 1970-01-01. The year must be from 1 to 9999.
    pub(crate) fn from_micros(micros: i64) -> Option<Self> {
        DAY_RANGE.contains(&micros.div_euclid(MICROS_PER_DAY)).then_some(Self(micros))
    }

    /// The current time.
    pub fn now() -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self(since.as_micros() as i64)
    }

    /// The date in UTC.
    pub fn date(self) -> Date {
        Date(self.0.div_euclid(MICROS_PER_DAY) as i32)
    }

    pub(crate) fn checked_add_days(self, days: i64) -> Option<Self> {
        Self::from_micros(self.0.checked_add(days.checked_mul(MICROS_PER_DAY)?)?)
    }
}

/// Reads a number with exactly `len` digits from the start of `text`.
fn digits(text: &mut &str, len: usize) -> Option<i64> {
    let head = text.get(..len).filter(|h| h.bytes().all(|b| b.is_ascii_digit()))?;
    *text = &text[len..];
    head.parse().ok()
}

fn literal(text: &mut &str, options: &[char]) -> Option<()> {
    *text = text.strip_prefix(options)?;
    Some(())
}

fn parse_date(text: &mut &str) -> Option<Date> {
    let year = digits(text, 4)?;
    literal(text, &['-'])?;
    let month = digits(text, 2)?;
    literal(text, &['-'])?;
    let day = digits(text, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Date::from_parts(year, month, day)
}

/// Reads `hh:mm[:ss[.ffffff]]` and an optional `Z` or `±hh:mm`. Returns microseconds.
fn parse_time(text: &mut &str) -> Option<i64> {
    let hours = digits(text, 2).filter(|h| *h < 24)?;
    literal(text, &[':'])?;
    let minutes = digits(text, 2).filter(|m| *m < 60)?;
    let mut micros = (hours * 60 + minutes) * 60_000_000;
    if literal(text, &[':']).is_some() {
        micros += digits(text, 2).filter(|s| *s < 60)? * 1_000_000;
        if literal(text, &['.']).is_some() {
            let len = text.bytes().take_while(u8::is_ascii_digit).count();
            let fraction = &text[..len];
            *text = &text[len..];
            micros += format!("{fraction:0<6}")[..6].parse::<i64>().ok().filter(|_| len > 0)?;
        }
    }
    if literal(text, &['Z', 'z']).is_some() || text.is_empty() {
        return Some(micros);
    }
    let sign = if text.starts_with('-') { 1 } else { -1 };
    literal(text, &['+', '-'])?;
    let offset_hours = digits(text, 2).filter(|h| *h < 24)?;
    let _ = literal(text, &[':']);
    let offset_minutes = digits(text, 2).filter(|m| *m < 60)?;
    Some(micros + sign * (offset_hours * 60 + offset_minutes) * 60_000_000)
}

impl FromStr for Date {
    type Err = ();

    fn from_str(mut text: &str) -> Result<Self, ()> {
        parse_date(&mut text).filter(|_| text.is_empty()).ok_or(())
    }
}

impl FromStr for Timestamp {
    type Err = ();

    /// Reads RFC 3339. The time and the offset are optional; the default is midnight UTC.
    fn from_str(mut text: &str) -> Result<Self, ()> {
        let midnight = parse_date(&mut text).ok_or(())?.midnight();
        if text.is_empty() {
            return Ok(midnight);
        }
        literal(&mut text, &['T', 't', ' ']).ok_or(())?;
        let micros = parse_time(&mut text).filter(|_| text.is_empty()).ok_or(())?;
        // An offset can move the time out of the years 1 to 9999.
        Self::from_micros(midnight.0 + micros).ok_or(())
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.parts();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let micros = self.0.rem_euclid(MICROS_PER_DAY);
        let (seconds, fraction) = (micros / 1_000_000, micros % 1_000_000);
        let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        write!(f, "{}T{h:02}:{m:02}:{s:02}", self.date())?;
        if fraction != 0 {
            write!(f, ".{}", format!("{fraction:06}").trim_end_matches('0'))?;
        }
        f.write_str("Z")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_day_survives_a_round_trip() {
        for days in DAY_RANGE.step_by(13) {
            let date = Date::from_days(days).unwrap();
            assert_eq!(date.to_string().parse(), Ok(date));
        }
        assert_eq!("1970-01-01".parse(), Ok(Date(0)));
        assert_eq!("2024-02-29".parse(), Ok(Date(19_782)));
        for bad in ["2023-02-29", "2024-13-01", "2024-1-01", "2024-01-01x", ""] {
            assert!(bad.parse::<Date>().is_err(), "{bad}");
        }
    }

    #[test]
    fn timestamps_use_utc() {
        let utc = |text: &str| text.parse::<Timestamp>().unwrap().to_string();
        assert_eq!(utc("2024-05-01T10:30:00+02:00"), "2024-05-01T08:30:00Z");
        assert_eq!(utc("2024-05-01 23:30-01:00"), "2024-05-02T00:30:00Z");
        assert_eq!(utc("1969-12-31T23:59:59.25Z"), "1969-12-31T23:59:59.25Z");
        assert_eq!(utc("2024-05-01"), "2024-05-01T00:00:00Z");
        for bad in [
            "2024-05-01T25:00Z",
            "2024-05-01T10:00é",
            "2024-05-01T10:00+99:99",
            "0001-01-01T00:00+01:00",
            "9999-12-31T23:30-01:00",
        ] {
            assert!(bad.parse::<Timestamp>().is_err(), "{bad}");
        }
    }
}
