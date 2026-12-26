//! Groups of dates, and their places on an axis without gaps.

use lobster_core::{Date, Value};

use crate::months::month_of;

/// A group whose first or last records are at least this many days from its end has only a part of its
/// days. Fewer days can be a weekend.
const MISSING: i64 = 3;

/// The size of a group of dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    /// A day.
    Day,
    /// A week of ISO 8601, from Monday.
    Week,
    /// A month.
    Month,
    /// Three months.
    Quarter,
    /// A year.
    Year,
}

impl Bucket {
    /// The name of the function in a query.
    pub(crate) fn function(self) -> &'static str {
        match self {
            Self::Day => "date",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        }
    }

    /// The place of a group. The next group has the next number.
    pub(crate) fn place(self, value: &Value<'_>) -> Option<i64> {
        let place = match (self, value) {
            (Self::Day, Value::Date(date)) => i64::from(date.days()),
            (Self::Year, Value::Int(year)) => *year,
            (_, Value::Str(text)) => {
                let year: i64 = text.get(..4)?.parse().ok()?;
                let part = |mark: &str| text.get(4..)?.strip_prefix(mark)?.parse::<i64>().ok();
                match self {
                    Self::Week => monday_of_first_week(year)? + part("-W")? - 1,
                    Self::Month => year * 12 + part("-")? - 1,
                    Self::Quarter => year * 4 + part("-Q")? - 1,
                    Self::Day | Self::Year => return None,
                }
            }
            _ => return None,
        };
        // A text such as 2025-13 has a place, but it is the one of another group.
        (self.label(place)? == value.to_string()).then_some(place)
    }

    /// The place of the group with a day.
    fn place_of(self, day: Date) -> i64 {
        match self {
            Self::Day => i64::from(day.days()),
            Self::Week => (i64::from(day.days()) + 3).div_euclid(7),
            Self::Month => month_of(day),
            Self::Quarter => month_of(day).div_euclid(3),
            Self::Year => month_of(day).div_euclid(12),
        }
    }

    /// The groups with the first and the last day, and whether each has only a part of its days.
    pub(crate) fn ends(self, first: Date, last: Date) -> [(i64, bool); 2] {
        [(first, -MISSING), (last, MISSING)].map(|(day, step)| {
            let place = self.place_of(day);
            let near = Date::from_days(i64::from(day.days()) + step);
            (place, near.is_some_and(|near| self.place_of(near) == place))
        })
    }

    /// The text of a group, the same as in an answer.
    pub(crate) fn label(self, place: i64) -> Option<String> {
        let year = |year: i64| (1..=9999).contains(&year).then_some(year);
        Some(match self {
            Self::Day => Date::from_days(place)?.to_string(),
            Self::Week => {
                let monday = Date::from_days(place.checked_mul(7)?.checked_sub(3)?)?;
                let (year, week) = monday.week();
                format!("{year:04}-W{week:02}")
            }
            Self::Month => {
                format!("{:04}-{:02}", year(place.div_euclid(12))?, place.rem_euclid(12) + 1)
            }
            Self::Quarter => {
                format!("{:04}-Q{}", year(place.div_euclid(4))?, place.rem_euclid(4) + 1)
            }
            Self::Year => year(place)?.to_string(),
        })
    }
}

/// The number of the week with 4 January, which is always week 1. Week 0 has 1970-01-01.
fn monday_of_first_week(year: i64) -> Option<i64> {
    let day: Date = format!("{year:04}-01-04").parse().ok()?;
    Some((i64::from(day.days()) + 3).div_euclid(7))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn the_first_and_the_last_group_can_have_a_part_of_their_days() {
        let parts = |bucket: Bucket, first: &str, last: &str| {
            let days = [first, last].map(|day| day.parse::<Date>().unwrap());
            let ends = bucket.ends(days[0], days[1]);
            for (day, (place, _)) in days.iter().zip(ends) {
                let text = bucket.label(place).unwrap();
                let start = match bucket {
                    Bucket::Day => day.to_string(),
                    Bucket::Week => format!("{:04}-W{:02}", day.week().0, day.week().1),
                    Bucket::Quarter => {
                        format!("{:04}-Q{}", day.parts().0, (day.parts().1 - 1) / 3 + 1)
                    }
                    Bucket::Month => day.to_string()[..7].to_owned(),
                    Bucket::Year => day.to_string()[..4].to_owned(),
                };
                assert_eq!(text, start);
            }
            ends.map(|(_, is_part)| is_part)
        };
        assert_eq!(parts(Bucket::Month, "2025-01-03", "2025-02-26"), [false, false]);
        assert_eq!(parts(Bucket::Month, "2025-01-04", "2025-02-25"), [true, true]);
        // Monday to Wednesday, and Friday to Sunday.
        assert_eq!(parts(Bucket::Week, "2025-01-01", "2025-01-10"), [false, false]);
        assert_eq!(parts(Bucket::Week, "2025-01-02", "2025-01-09"), [true, true]);
        assert_eq!(parts(Bucket::Quarter, "2025-04-03", "2025-08-31"), [false, true]);
        assert_eq!(parts(Bucket::Year, "1969-02-01", "2025-12-29"), [true, false]);
        assert_eq!(parts(Bucket::Day, "1969-12-31", "2025-06-15"), [false, false]);
    }
}
