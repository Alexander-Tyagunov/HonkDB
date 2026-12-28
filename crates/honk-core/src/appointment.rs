//! A future local time in a place: the dentist on 3 May at 09:00 in Paris.

use std::cmp::Ordering;
use std::fmt;

use crate::error::{ErrorCode, InputError};
use crate::{Date, Timestamp, Zone};

/// A local time and its time zone.
///
/// The moment in UTC is not stored, because governments change the rules of their zones. It comes
/// from the rules in the program, so new rules correct it without a change of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appointment {
    /// The numbers that a clock on the wall shows.
    local: Timestamp,
    zone: Zone,
}

impl Appointment {
    pub(crate) fn new(local: Timestamp, zone: Zone) -> Self {
        Self { local, zone }
    }

    /// The time zone of the place.
    pub fn zone(&self) -> Zone {
        self.zone
    }

    /// The day in the place.
    pub fn date(&self) -> Date {
        self.local.date()
    }

    pub(crate) fn local(&self) -> Timestamp {
        self.local
    }

    /// The moment in UTC, with the rules of this program. A local time that occurs two times means
    /// the first one, and one that the clocks skip uses the offset from before the change.
    pub fn moment(&self) -> Timestamp {
        // Only a time at the start of year 1 or at the end of year 9999 has no moment.
        self.zone.moment(self.local).unwrap_or(self.local)
    }

    /// Reads `2027-05-03T09:00[Europe/Paris]` or `2027-05-03 09:00 Europe/Paris`. Without a zone, it
    /// is a local time of `zone`. A text with an offset must agree with the rules of the zone.
    pub(crate) fn read(text: &str, zone: Zone) -> Result<Self, InputError> {
        let wrong = || {
            let short: String = text.chars().take(100).collect();
            InputError::new(format!("'{short}' is not a valid appointment"))
                .public("a value is not a valid appointment")
                .code(ErrorCode::InvalidValue)
                .hint("write an appointment as 2027-05-03T09:00[Europe/Paris]")
        };
        let (time, zone) = match text.strip_suffix(']') {
            Some(text) => {
                let (time, name) = text.split_once('[').ok_or_else(wrong)?;
                (time, Zone::find(name)?)
            }
            // The name is after the second space: the first one can be before the time.
            None => match text.rsplit_once(' ') {
                Some((time, name)) if name.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                    (time, Zone::find(name)?)
                }
                _ => (text, zone),
            },
        };
        let time = time.trim_end();
        // In UTC, the numbers of a text without an offset do not change.
        let local = Timestamp::read(time, Zone::UTC).ok_or_else(wrong)?;
        if time.len() <= "2027-05-03".len() {
            return Err(wrong());
        }
        if Timestamp::has_offset(time) {
            let local = zone.local(local);
            let offset_fits = Timestamp::read(Timestamp::without_offset(time), Zone::UTC);
            if offset_fits != Some(local) {
                return Err(InputError::new(format!("the offset is not that of {}", zone.name()))
                    .code(ErrorCode::InvalidValue)
                    .hint("leave the offset out: 2027-05-03T09:00[Europe/Paris]"));
            }
            return Ok(Self { local, zone });
        }
        Ok(Self { local, zone })
    }

    /// The order of the moments. Two places with the same moment are different appointments.
    pub(crate) fn compare(&self, other: &Self) -> Ordering {
        self.moment().cmp(&other.moment())
    }
}

/// The form of RFC 9557, without an offset.
impl fmt::Display for Appointment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let local = self.local.to_string();
        write!(f, "{}[{}]", local.trim_end_matches('Z'), self.zone.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Appointment, InputError> {
        Appointment::read(text, Zone::find("Asia/Tokyo").unwrap())
    }

    #[test]
    fn each_form_gives_the_local_time_and_the_zone() {
        for (text, shown, moment) in [
            (
                "2027-05-03T09:00[Europe/Paris]",
                "2027-05-03T09:00:00[Europe/Paris]",
                "2027-05-03T07:00:00Z",
            ),
            (
                "2027-05-03 09:00 europe/paris",
                "2027-05-03T09:00:00[Europe/Paris]",
                "2027-05-03T07:00:00Z",
            ),
            (
                "2027-05-03T09:00+02:00[Europe/Paris]",
                "2027-05-03T09:00:00[Europe/Paris]",
                "2027-05-03T07:00:00Z",
            ),
            ("2027-05-03 09:00", "2027-05-03T09:00:00[Asia/Tokyo]", "2027-05-03T00:00:00Z"),
            ("2027-05-03T09:00[UTC]", "2027-05-03T09:00:00[UTC]", "2027-05-03T09:00:00Z"),
            // The clocks skip this time, and the next one occurs two times.
            (
                "2027-03-28T02:30[Europe/Paris]",
                "2027-03-28T02:30:00[Europe/Paris]",
                "2027-03-28T01:30:00Z",
            ),
            (
                "2027-10-31T02:30[Europe/Paris]",
                "2027-10-31T02:30:00[Europe/Paris]",
                "2027-10-31T00:30:00Z",
            ),
        ] {
            let found = read(text).unwrap();
            assert_eq!(found.to_string(), shown);
            assert_eq!(found.moment().to_string(), moment, "{text}");
            assert_eq!(read(shown).unwrap(), found);
        }
    }

    #[test]
    fn a_wrong_text_gives_an_error() {
        for text in [
            "",
            "]",
            "[UTC]",
            "2027-05-03",
            "2027-05-03[Europe/Paris]",
            "2027-05-03T09:00[Europe/Pariss]",
            "2027-05-03T09:00[+02:00]",
            "2027-05-03T09:00[]",
            "2027-05-03T09:00+03:00[Europe/Paris]",
            "2027-05-03T07:00Z[Europe/Paris]",
            "2027-05-03T25:00[Europe/Paris]",
            "tomorrow",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }
}
