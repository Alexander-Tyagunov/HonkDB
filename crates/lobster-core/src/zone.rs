//! Time zones: which day and which local time a timestamp has in a place.
//!
//! The rules come from the IANA time zone database inside the program. Thus each computer gives
//! the same answer, and the program reads no files of the operating system.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use lobster_store::Feature;
use serde::{Deserialize, Serialize};

use crate::error::InputError;
use crate::time::MICROS_PER_DAY;
use crate::writer::Writer;
use crate::{Catalog, Date, Result, Timestamp};

/// The zones that this program used until now. Each one stays in memory: there are about 600, and
/// a zone has a few kilobytes.
static USED: Mutex<BTreeMap<&'static str, &'static TimeZone>> = Mutex::new(BTreeMap::new());

const MICROS_PER_SECOND: i64 = 1_000_000;

/// A time zone, for example `Europe/Berlin`.
#[derive(Clone, Copy)]
pub struct Zone {
    name: &'static str,
    /// `None` is UTC.
    rules: Option<&'static TimeZone>,
}

/// The time zone of a database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneSetting {
    /// The name in the IANA time zone database.
    pub name: String,
    /// The version of the rules in the program that set the zone, for example `2026f`.
    pub rules: String,
}

impl Zone {
    /// The zone without an offset. It is the default.
    pub const UTC: Self = Self { name: "UTC", rules: None };

    /// Finds a zone by its name. Upper and lower case are the same.
    pub fn find(name: &str) -> std::result::Result<Self, InputError> {
        let Some((name, data)) = jiff_tzdb::get(name) else {
            let short: String = name.chars().take(100).collect();
            // An offset does not know summer and winter time, so it is not a zone.
            let hint = "use a name such as Europe/Berlin or America/New_York";
            return Err(InputError::unknown("time zone", &short, Self::names()).hint(hint));
        };
        if matches!(name, "UTC" | "Etc/UTC") {
            return Ok(Self::UTC);
        }
        let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rules) = used.get(name) {
            return Ok(Self { name, rules: Some(rules) });
        }
        let rules = TimeZone::tzif(name, data).map_err(|error| {
            InputError::new(format!("the rules of the time zone {name} are damaged: {error}"))
        })?;
        let rules = &*Box::leak(Box::new(rules));
        used.insert(name, rules);
        Ok(Self { name, rules: Some(rules) })
    }

    /// The names of all zones, in order.
    pub fn names() -> impl Iterator<Item = &'static str> {
        jiff_tzdb::available()
    }

    /// The version of the time zone database in this program, for example `2026f`.
    pub fn rules_version() -> &'static str {
        jiff_tzdb::VERSION
    }

    /// The name, for example `Europe/Berlin`.
    pub fn name(self) -> &'static str {
        self.name
    }

    /// The current date in this zone.
    pub fn today(self) -> Date {
        self.date(Timestamp::now())
    }

    /// The date of a timestamp in this zone.
    pub fn date(self, at: Timestamp) -> Date {
        self.local(at).date()
    }

    /// The first moment of a day. In a few zones, some days start at 01:00.
    pub fn midnight(self, date: Date) -> Timestamp {
        let utc = date.midnight();
        let Some(rules) = self.rules else { return utc };
        let start = civil(utc).and_then(|local| local.date().to_zoned_datetime(rules.clone()).ok());
        start.map_or(utc, |start| clamp(start.timestamp().as_microsecond()))
    }

    /// The last microsecond of a day.
    pub(crate) fn last_moment(self, date: Date) -> Timestamp {
        match Date::from_days(i64::from(date.0) + 1) {
            Some(next) => Timestamp(self.midnight(next).0 - 1),
            None => Timestamp(date.midnight().0 + MICROS_PER_DAY - 1),
        }
    }

    /// The local time, as a timestamp with the numbers that a clock on the wall shows.
    pub(crate) fn local(self, at: Timestamp) -> Timestamp {
        clamp(at.0 + self.offset(at) * MICROS_PER_SECOND)
    }

    /// The moment of a local time. A time that occurs two times means the first one. A time that
    /// does not exist uses the offset from before the change, see RFC 5545, 3.3.5.
    pub(crate) fn moment(self, local: Timestamp) -> Option<Timestamp> {
        let Some(rules) = self.rules else { return Some(local) };
        let at = rules.to_timestamp(civil(local)?).ok()?;
        Timestamp::from_micros(at.as_microsecond())
    }

    /// The seconds that the local time is ahead of UTC.
    fn offset(self, at: Timestamp) -> i64 {
        let Some(rules) = self.rules else { return 0 };
        jiff::Timestamp::from_microsecond(at.0)
            .map_or(0, |at| i64::from(rules.to_offset(at).seconds()))
    }

    /// The local time with its offset, for example `2026-07-01T09:00:00+02:00`.
    pub fn show(self, at: Timestamp) -> String {
        let offset = self.offset(at);
        // Before about 1900, some offsets have seconds, which RFC 3339 cannot write.
        if self.rules.is_none()
            || offset % 60 != 0
            || self.local(at).0 != at.0 + offset * MICROS_PER_SECOND
        {
            return at.to_string();
        }
        let local = self.local(at).to_string();
        let (sign, minutes) = (if offset < 0 { '-' } else { '+' }, offset.abs() / 60);
        format!("{}{sign}{:02}:{:02}", local.trim_end_matches('Z'), minutes / 60, minutes % 60)
    }
}

/// Keeps a time in the years 1 to 9999.
fn clamp(micros: i64) -> Timestamp {
    let (first, last) = (Date::FIRST.midnight(), Date::LAST.midnight());
    Timestamp(micros.clamp(first.0, last.0 + MICROS_PER_DAY - 1))
}

fn civil(local: Timestamp) -> Option<DateTime> {
    let (year, month, day) = local.date().parts();
    let micros = local.micros_of_day();
    let (seconds, micros) = (micros / MICROS_PER_SECOND, micros % MICROS_PER_SECOND);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    DateTime::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        i32::try_from(micros * 1000).ok()?,
    )
    .ok()
}

impl Eq for Zone {}

impl PartialEq for Zone {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl fmt::Debug for Zone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl Catalog {
    /// The time zone of the database. It gives a timestamp its day, and gives the day of `today()`.
    pub fn zone(&self) -> std::result::Result<Zone, InputError> {
        self.zone.as_ref().map_or(Ok(Zone::UTC), |zone| Zone::find(&zone.name))
    }
}

impl Writer<'_> {
    /// Sets the time zone of the database. The stored timestamps do not change.
    pub fn set_zone(&mut self, zone: Zone) -> Result<()> {
        if self.catalog.zone()? == zone {
            return Ok(());
        }
        self.catalog.zone = (zone != Zone::UTC).then(|| ZoneSetting {
            name: zone.name.to_owned(),
            rules: Zone::rules_version().to_owned(),
        });
        if self.catalog.zone.is_some() {
            self.txn.use_feature(Feature::TimeZone)?;
        }
        // A timestamp can have another day now.
        self.must_read.extend(0..self.catalog.collections.len());
        self.change_schema();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn a_moment_has_its_day_in_the_zone() {
        for (zone, moment, day, shown) in [
            ("Europe/Berlin", "2026-12-31T23:30:00Z", "2027-01-01", "2027-01-01T00:30:00+01:00"),
            ("america/new_york", "2026-07-01T03:59:59Z", "2026-06-30", "2026-06-30T23:59:59-04:00"),
            (
                "Asia/Kathmandu",
                "2026-07-01T18:15:00.5Z",
                "2026-07-02",
                "2026-07-02T00:00:00.5+05:45",
            ),
            ("Etc/UTC", "2026-07-01T18:15:00Z", "2026-07-01", "2026-07-01T18:15:00Z"),
        ] {
            let zone = Zone::find(zone).unwrap();
            assert_eq!(zone.date(at(moment)).to_string(), day);
            assert_eq!(zone.show(at(moment)), shown);
            assert_eq!(at(shown), at(moment));
        }
        for bad in ["", "Berlin", "+02:00", "Europe/Berlin ", "../etc/passwd", "é"] {
            assert!(Zone::find(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn local_times_follow_a_clock_change() {
        for (zone, local, moment) in [
            // In spring, 02:30 does not exist.
            ("Europe/Berlin", "2026-03-29T01:59", "2026-03-29T00:59Z"),
            ("Europe/Berlin", "2026-03-29T02:30", "2026-03-29T01:30Z"),
            ("Europe/Berlin", "2026-03-29T03:00", "2026-03-29T01:00Z"),
            // In autumn, 02:30 occurs two times.
            ("Europe/Berlin", "2026-10-25T02:30", "2026-10-25T00:30Z"),
            ("Europe/Berlin", "2026-10-25T03:00", "2026-10-25T02:00Z"),
            ("America/New_York", "2026-03-08T02:30", "2026-03-08T07:30Z"),
            ("America/New_York", "2026-11-01T01:30", "2026-11-01T05:30Z"),
        ] {
            assert_eq!(Zone::find(zone).unwrap().moment(at(local)), Some(at(moment)), "{local}");
        }
    }

    #[test]
    fn a_day_starts_at_its_first_moment() {
        for (zone, day, start, hours) in [
            ("Europe/Berlin", "2026-03-29", "2026-03-28T23:00Z", 23),
            ("Europe/Berlin", "2026-10-25", "2026-10-24T22:00Z", 25),
            // The clock went from 00:00 to 01:00.
            ("America/Sao_Paulo", "2018-11-04", "2018-11-04T03:00Z", 23),
            // The clock went from 23:30 to 00:30.
            ("America/Toronto", "1919-03-31", "1919-03-31T04:30Z", 24),
            // Samoa had no 30 December.
            ("Pacific/Apia", "2011-12-31", "2011-12-30T10:00Z", 24),
        ] {
            let (zone, date) = (Zone::find(zone).unwrap(), day.parse::<Date>().unwrap());
            assert_eq!(zone.midnight(date), at(start), "{zone:?} {day}");
            let length = zone.last_moment(date).0 + 1 - zone.midnight(date).0;
            let expected = if hours == 24 && day == "1919-03-31" { 47 } else { hours * 2 };
            assert_eq!(length, expected * 1_800_000_000, "{zone:?} {day}");
        }
    }

    #[test]
    fn each_zone_works_for_all_years() {
        assert!(Zone::names().count() > 500);
        for name in Zone::names() {
            let zone = Zone::find(name).unwrap();
            for days in (Date::FIRST.0..=Date::LAST.0).step_by(40_009).chain([Date::LAST.0]) {
                let date = Date(days);
                let (start, end) = (zone.midnight(date), zone.last_moment(date));
                assert!(start <= end, "{name} {date}");
                if days > Date::FIRST.0 && days < Date::LAST.0 {
                    assert_eq!((zone.date(start), zone.date(end)), (date, date), "{name}");
                }
                assert_eq!(at(&zone.show(start)), start, "{name}");
            }
        }
    }
}
