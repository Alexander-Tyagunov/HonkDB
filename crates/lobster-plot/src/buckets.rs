//! Groups of dates, and their places on an axis without gaps.

use lobster_core::{Date, Value};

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
