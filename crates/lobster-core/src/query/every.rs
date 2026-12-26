//! The times of a scheduled action: `every monday, friday at 09:00 "Europe/Berlin" skip missed do …`.

use super::action::Action;
use super::bind::Result;
use super::lexer::Token;
use super::names::{Use, is_same_list};
use super::parser::{Parser, whole};
use crate::error::InputError;
use crate::time::MICROS_PER_DAY;
use crate::{Catalog, Date, Timestamp, Zone};

const MICROS_PER_MINUTE: i64 = 60_000_000;
const MINUTES_PER_DAY: i64 = 24 * 60;
/// Two planned days are never further from each other: a month without a day 31 is between two
/// months with one.
const MAX_GAP: i64 = 64;
const WEEKDAYS: [&str; 7] =
    ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const EXAMPLE: &str = "for example: every day at 09:00 do delete drafts where day < today() - 30";

/// A scheduled action without checked types.
pub(crate) struct Plan {
    every: Every,
    zone: Option<Zone>,
    /// A run that is late because nothing could run it does not happen.
    pub(crate) skips_missed: bool,
    pub(crate) actions: Vec<Action>,
}

#[derive(PartialEq, Eq)]
enum Every {
    /// Microseconds between two runs. The runs are at multiples of it after 1970, so the clock on
    /// the wall has no effect.
    Interval(i64),
    /// The microseconds after midnight.
    Day(Days, i64),
}

#[derive(PartialEq, Eq)]
enum Days {
    /// From Monday to Sunday.
    Week([bool; 7]),
    /// A month without this day has no run.
    Month(u32),
    LastOfMonth,
}

pub(crate) fn plan(text: &str) -> Result<Plan> {
    whole(text, Parser::plan, "the end of the action")
}

impl Parser {
    fn plan(&mut self) -> Result<Plan> {
        if !self.eat_word("every") {
            return Err(self.unexpected("'every'").hint(EXAMPLE));
        }
        let every = self.every()?;
        let zone = match self.peek().clone() {
            Token::Text(name) => {
                let zone = Zone::find(&name).map_err(|error| error.at(self.span()))?;
                self.skip_token();
                Some(zone)
            }
            _ => None,
        };
        let skips_missed = self.eat_word("skip");
        if skips_missed && !self.eat_word("missed") {
            return Err(self.unexpected("'missed'"));
        }
        if !self.eat_word("do") {
            return Err(self.unexpected("'do' and an action").hint(EXAMPLE));
        }
        Ok(Plan { every, zone, skips_missed, actions: self.actions()? })
    }

    fn every(&mut self) -> Result<Every> {
        let start = self.span();
        let count = self.digits(1..=4);
        for (one, many, minutes) in [("minute", "minutes", 1), ("hour", "hours", 60)] {
            if self.eat_word(one) || self.eat_word(many) {
                let minutes = count.unwrap_or(1) * minutes;
                if !(1..=MINUTES_PER_DAY).contains(&minutes) {
                    let error =
                        InputError::new("the time between two runs is from 1 minute to 24 hours");
                    return Err(error.at(start));
                }
                return Ok(Every::Interval(minutes * MICROS_PER_MINUTE));
            }
        }
        if count.is_some() {
            return Err(self.unexpected("minutes or hours").hint(EXAMPLE));
        }
        let days = if self.eat_word("day") {
            Days::Week([true; 7])
        } else if self.eat_word("weekday") {
            Days::Week([true, true, true, true, true, false, false])
        } else if self.eat_word("month") {
            if !self.eat_word("on") {
                let hint =
                    "for example: every month on 1 at 09:00, or: every month on last at 18:00";
                return Err(self.unexpected("'on' and a day").hint(hint));
            }
            let place = self.span();
            if self.eat_word("last") {
                Days::LastOfMonth
            } else {
                let day = self.digits(1..=2).filter(|day| (1..=31).contains(day));
                let day = day.ok_or_else(|| {
                    InputError::new("the day of a month is from 1 to 31, or 'last'").at(place)
                })?;
                Days::Month(day as u32)
            }
        } else {
            let mut week = [false; 7];
            for day in self.list(Self::weekday)? {
                week[day] = true;
            }
            Days::Week(week)
        };
        if !self.eat_word("at") {
            return Err(self.unexpected("'at' and a time").hint(EXAMPLE));
        }
        let place = self.span();
        let time = (|| {
            let hour = self.digits(2..=2).filter(|hour| *hour < 24)?;
            self.expect(":").ok()?;
            let minute = self.digits(2..=2).filter(|minute| *minute < 60)?;
            Some((hour * 60 + minute) * MICROS_PER_MINUTE)
        })();
        let time = time.ok_or_else(|| {
            InputError::new("the time is not valid").hint("write it as 09:00 or 17:30").at(place)
        })?;
        Ok(Every::Day(days, time))
    }

    fn weekday(&mut self) -> Result<usize> {
        let day = WEEKDAYS.iter().position(|day| self.eat_word(day));
        day.ok_or_else(|| {
            self.unexpected("a number of minutes or hours, day, weekday, monday or month")
                .hint(EXAMPLE)
        })
    }

    /// Reads a whole number when it has this many digits.
    fn digits(&mut self, count: std::ops::RangeInclusive<usize>) -> Option<i64> {
        let Token::Number(digits) = self.peek() else { return None };
        let number = digits.parse().ok().filter(|_| count.contains(&digits.len()))?;
        self.skip_token();
        Some(number)
    }
}

impl Plan {
    /// The zone of the times and of `today()`.
    pub(crate) fn zone(&self, catalog: &Catalog) -> Result<Zone> {
        self.zone.map_or_else(|| catalog.zone(), Ok)
    }

    pub(crate) fn check(&mut self, catalog: &Catalog) -> Result<()> {
        let zone = self.zone(catalog)?;
        self.actions.iter_mut().try_for_each(|action| action.check(catalog, zone, None))
    }

    /// The names in the actions, with what they mean.
    pub(super) fn uses(&self, catalog: &Catalog) -> Result<Vec<Use>> {
        let zone = self.zone(catalog)?;
        let mut uses = Vec::new();
        for action in &self.actions {
            uses.extend(action.uses(catalog, zone)?);
        }
        Ok(uses)
    }

    /// Compares all but the names, see `query/names.rs`.
    pub(super) fn has_same_parts(&self, other: &Self) -> bool {
        let Self { every, zone, skips_missed, actions } = self;
        *every == other.every
            && *zone == other.zone
            && *skips_missed == other.skips_missed
            && is_same_list(actions, &other.actions, Action::has_same_parts)
    }

    /// The newest planned time that is not after `now`.
    pub(crate) fn latest(&self, now: Timestamp, zone: Zone) -> Option<Timestamp> {
        match &self.every {
            Every::Interval(step) => Timestamp::from_micros(now.0 - now.0.rem_euclid(*step)),
            Every::Day(days, time) => {
                // With a clock change at midnight, a run can move to the next day.
                let today = i64::from(zone.date(now).0);
                let planned = |day| days.moment(day, *time, zone);
                (today - MAX_GAP..=today + 1).rev().filter_map(planned).find(|at| *at <= now)
            }
        }
    }

    /// The first planned time after `now`.
    pub(crate) fn next(&self, now: Timestamp, zone: Zone) -> Option<Timestamp> {
        match &self.every {
            Every::Interval(step) => Timestamp::from_micros(now.0 - now.0.rem_euclid(*step) + step),
            Every::Day(days, time) => {
                let today = i64::from(zone.date(now).0);
                let planned = |day| days.moment(day, *time, zone);
                (today - 1..=today + MAX_GAP).filter_map(planned).find(|at| *at > now)
            }
        }
    }
}

impl Days {
    /// The moment of the run on this day. Each day has one moment, also when its clock shows the
    /// time two times or never.
    fn moment(&self, day: i64, time: i64, zone: Zone) -> Option<Timestamp> {
        let date = Date::from_days(day)?;
        let is_planned = match self {
            Self::Week(week) => week[date.weekday() as usize - 1],
            Self::Month(day) => date.parts().2 == *day,
            Self::LastOfMonth => Date::from_days(day + 1).is_none_or(|next| next.parts().2 == 1),
        };
        let local = Timestamp::from_micros(day * MICROS_PER_DAY + time)?;
        if is_planned { zone.moment(local) } else { None }
    }
}
