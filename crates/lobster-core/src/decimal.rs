//! Exact decimal numbers with nine digits after the point.

use std::fmt;
use std::str::FromStr;

const DIGITS: usize = 9;
const ONE: i128 = 10i128.pow(DIGITS as u32);

/// An exact decimal number, stored as a count of 10^-9 units.
///
/// The fixed scale makes sums exact, and makes keys and comparisons simple.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decimal(pub(crate) i128);

impl Decimal {
    /// Converts a float. Returns `None` when it is not finite or is too large.
    pub fn from_f64(v: f64) -> Option<Self> {
        // The shortest text of a float is the number that the user wrote.
        format!("{v}").parse().ok().or_else(|| {
            let units = (v * ONE as f64).round();
            (units.abs() < 1e37).then_some(Self(units as i128))
        })
    }

    /// Converts to the nearest float.
    pub fn to_f64(self) -> f64 {
        /// A float holds each whole number up to this one, so only the division rounds.
        const MAX_EXACT: u128 = 1 << 53;
        let units = self.0.unsigned_abs();
        if units <= MAX_EXACT {
            return self.0 as f64 / ONE as f64;
        }
        let value = nearest_quotient(units);
        if self.0 < 0 { -value } else { value }
    }

    /// Returns the integer when there is nothing after the point.
    pub(crate) fn to_int(self) -> Option<i64> {
        if self.0 % ONE == 0 { i64::try_from(self.0 / ONE).ok() } else { None }
    }

    /// Rounds half away from zero to `digits` digits after the point.
    pub(crate) fn round(self, digits: u32) -> Self {
        let unit = 10i128.pow((DIGITS as u32).saturating_sub(digits));
        Self(div_round(self.0, unit).saturating_mul(unit))
    }

    pub(crate) fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    pub(crate) fn checked_sub(self, other: Self) -> Option<Self> {
        self.0.checked_sub(other.0).map(Self)
    }

    pub(crate) fn checked_mul(self, other: Self) -> Option<Self> {
        // Split one side, so the intermediate product stays small.
        let (whole, part) = (self.0 / ONE, self.0 % ONE);
        let fraction = div_round(part.checked_mul(other.0)?, ONE);
        whole.checked_mul(other.0)?.checked_add(fraction).map(Self)
    }

    /// Divides and rounds half away from zero. Returns `None` for a zero divisor or an overflow.
    pub(crate) fn checked_div(self, other: Self) -> Option<Self> {
        if other.0 == 0 {
            return None;
        }
        Some(Self(div_round(self.0.checked_mul(ONE)?, other.0)))
    }
}

fn div_round(a: i128, b: i128) -> i128 {
    let (quotient, rest) = (a / b, a % b);
    if rest.unsigned_abs() >= b.unsigned_abs().div_ceil(2) {
        quotient + a.signum() * b.signum()
    } else {
        quotient
    }
}

impl From<i64> for Decimal {
    fn from(v: i64) -> Self {
        Self(i128::from(v) * ONE)
    }
}

impl FromStr for Decimal {
    type Err = ();

    /// Reads `-12.5`. More than nine digits after the point is an error, not a rounding.
    fn from_str(text: &str) -> Result<Self, ()> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
        let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if whole.is_empty() || part.len() > DIGITS || !all_digits(whole) || !all_digits(part) {
            return Err(());
        }
        let whole: i128 = whole.parse().map_err(|_| ())?;
        let part: i128 = format!("{part:0<DIGITS$}").parse().map_err(|_| ())?;
        let units = whole.checked_mul(ONE).and_then(|w| w.checked_add(part)).ok_or(())?;
        Ok(Self(if negative { -units } else { units }))
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let units = self.0.unsigned_abs();
        let (whole, part) = (units / ONE as u128, units % ONE as u128);
        if part == 0 {
            return f.pad(&format!("{sign}{whole}"));
        }
        let part = format!("{part:0DIGITS$}");
        f.pad(&format!("{sign}{whole}.{}", part.trim_end_matches('0')))
    }
}

/// Divides by [`ONE`] and rounds one time, to the nearest float. `units` must be more than 2^53.
///
/// It divides the first 96 bits in steps of 32. That gives more digits than a float has, and the last bit
/// tells if something is left, so a number near the middle of two floats goes to the correct side.
fn nearest_quotient(units: u128) -> f64 {
    const DIVISOR: u64 = ONE as u64;
    const LOW: u64 = u32::MAX as u64;
    let shift = units.leading_zeros();
    let bits = units << shift;
    let (high, low) = ((bits >> 64) as u64, bits as u64);
    let step = |rest: u64, next: u64| {
        let part = (rest << 32) | next;
        (part / DIVISOR, part % DIVISOR)
    };
    let (first, rest) = step(0, high >> 32);
    let (second, rest) = step(rest, high & LOW);
    let (third, rest) = step(rest, low >> 32);
    let is_more = (third & 7) | rest | (low & LOW) != 0;
    // `first` is from 2 to 4, so this has 63 or 64 bits.
    let quotient = (first << 61) | (second << 29) | (third >> 3) | u64::from(is_more);
    // The steps left out 32 bits and the quotient 3. This power of two is exact.
    let scale = f64::from_bits(u64::from(1023 + 35 - shift) << 52);
    quotient as f64 * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn arithmetic_is_exact_and_rounds_half_away_from_zero() {
        assert_eq!(dec("0.1").checked_add(dec("0.2")), Some(dec("0.3")));
        assert_eq!(dec("19.99").checked_mul(dec("-3")), Some(dec("-59.97")));
        assert_eq!(dec("1").checked_div(dec("3")), Some(dec("0.333333333")));
        assert_eq!(dec("-2").checked_div(dec("3")), Some(dec("-0.666666667")));
        assert_eq!(Decimal(1).checked_mul(dec("0.5")), Some(Decimal(1)));
        assert_eq!(Decimal(1).checked_mul(dec("0.4")), Some(Decimal(0)));
        assert_eq!(dec("1").checked_div(dec("0")), None);
    }

    #[test]
    fn a_decimal_becomes_the_nearest_float() {
        // The standard library reads a text exactly.
        let assert_nearest = |units: i128| {
            let decimal = Decimal(units);
            let expected: f64 = decimal.to_string().parse().unwrap();
            assert_eq!(decimal.to_f64().to_bits(), expected.to_bits(), "{decimal}");
        };
        let mut seed = 7u128;
        for i in 0..200_000 {
            // A generator of Lehmer, which is good enough for a test.
            seed = seed.wrapping_mul(0xda94_2042_e4dd_58b5) | 1;
            let units = ((seed ^ (seed >> 64)) >> (i % 80 + 1)) as i128;
            assert_nearest(units);
            assert_nearest(-units);
        }
        for units in [0, 1, 1 << 53, (1 << 53) + 1, i128::MAX, i128::MIN + 1, i128::MIN] {
            assert_nearest(units);
        }
        // The middle of two floats, and its neighbours.
        for power in 0..42 {
            for odd in [(1i128 << 53) + 1, (1 << 53) + 3, (1 << 54) - 1] {
                let Some(middle) = (odd << power).checked_mul(ONE) else { continue };
                for near in -1..=1 {
                    assert_nearest(middle + near);
                }
            }
        }
    }

    #[test]
    fn text_survives_a_round_trip() {
        for text in ["0", "-0.5", "12.34", "100000000000000000000.000000001"] {
            assert_eq!(dec(text).to_string(), text);
        }
        for bad in ["", "-", ".5", "1.2.3", "1e5", "+1", "0.1234567891"] {
            assert!(bad.parse::<Decimal>().is_err(), "{bad}");
        }
        assert_eq!(Decimal::from_f64(49.99), Some(dec("49.99")));
        assert_eq!(Decimal::from_f64(f64::NAN), None);
    }
}
