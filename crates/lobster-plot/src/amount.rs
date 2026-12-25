//! Numbers that stay exact outside the engine.

use std::cmp::Ordering;

use lobster_core::{Decimal, InputError, Type, Value};

use crate::Result;

/// A decimal has nine digits after the point.
const ONE: i128 = 1_000_000_000;
const DIGITS: usize = 9;

/// A number of a group. Sums of integers, decimals and money are exact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amount(Number);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Number {
    /// In units of 10^-9, as in [`Decimal`], whose own sum is not public.
    Exact(i128),
    Float(f64),
}

impl Amount {
    pub(crate) const ZERO: Self = Self(Number::Exact(0));

    /// Reads the value of an answer. A null gives `None`.
    pub(crate) fn read(value: &Value<'_>) -> Result<Option<Self>> {
        let number = match value {
            Value::Null => return Ok(None),
            Value::Int(v) => Number::Exact(i128::from(*v) * ONE),
            Value::Decimal(v) => Number::Exact(units(*v).ok_or_else(too_large)?),
            Value::Float(v) if v.is_finite() => Number::Float(*v),
            Value::Float(_) => return Err(too_large()),
            _ => return Err(InputError::new("the answer has a value that is not a number")),
        };
        Ok(Some(Self(number)))
    }

    /// Makes an amount from a float. A number that is not finite gives `None`.
    pub fn from_f64(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(Number::Float(value)))
    }

    pub(crate) fn from_count(count: u64) -> Self {
        Self(Number::Exact(i128::from(count) * ONE))
    }

    pub(crate) fn from_units(units: i128) -> Self {
        Self(Number::Exact(units))
    }

    /// The units of 10^-9. A float becomes the nearest lower unit.
    pub(crate) fn units(self) -> Option<i128> {
        match self.0 {
            Number::Exact(units) => Some(units),
            // The cast of a larger number would give the end of the range.
            Number::Float(v) if v.abs() < 1e18 => Some((v * ONE as f64).floor() as i128),
            Number::Float(_) => None,
        }
    }

    pub(crate) fn plus(self, other: Self) -> Result<Self> {
        let sum = match (self.0, other.0) {
            (Number::Exact(a), Number::Exact(b)) => {
                Number::Exact(a.checked_add(b).ok_or_else(too_large)?)
            }
            _ => {
                let sum = self.to_f64() + other.to_f64();
                Number::Float(if sum.is_finite() { sum } else { return Err(too_large()) })
            }
        };
        Ok(Self(sum))
    }

    /// The nearest float. It is only for drawing.
    pub fn to_f64(self) -> f64 {
        match self.0 {
            Number::Exact(units) => units as f64 / ONE as f64,
            Number::Float(v) => v,
        }
    }

    pub(crate) fn is_negative(self) -> bool {
        self.compare(Self::ZERO).is_lt()
    }

    pub(crate) fn compare(self, other: Self) -> Ordering {
        match (self.0, other.0) {
            (Number::Exact(a), Number::Exact(b)) => a.cmp(&b),
            _ => self.to_f64().total_cmp(&other.to_f64()),
        }
    }

    /// The exact value for a table.
    pub(crate) fn value(self) -> Value<'static> {
        match self.0 {
            Number::Exact(units) => match text(units).parse() {
                Ok(exact) => Value::Decimal(exact),
                Err(()) => Value::Float(self.to_f64()),
            },
            Number::Float(v) => Value::Float(v),
        }
    }

    /// All digits for a person. An amount of money has the digits of its currency.
    pub fn show(self, ty: &Type) -> String {
        self.value().show(ty)
    }
}

fn units(decimal: Decimal) -> Option<i128> {
    let text = decimal.to_string();
    let (is_negative, digits) =
        text.strip_prefix('-').map_or((false, text.as_str()), |digits| (true, digits));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let part: i128 = format!("{part:0<DIGITS$}").parse().ok()?;
    let units = whole.parse::<i128>().ok()?.checked_mul(ONE)?.checked_add(part)?;
    Some(if is_negative { -units } else { units })
}

fn text(units: i128) -> String {
    let sign = if units < 0 { "-" } else { "" };
    let (whole, part) = (units.unsigned_abs() / ONE as u128, units.unsigned_abs() % ONE as u128);
    format!("{sign}{whole}.{part:0DIGITS$}")
}

fn too_large() -> InputError {
    InputError::new("the numbers are too large to draw")
        .hint("filter the records, or use a larger unit in a query")
}
