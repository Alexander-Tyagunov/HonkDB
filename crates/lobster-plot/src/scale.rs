//! Round numbers for axes, and numbers as short text.

/// A place on an axis and its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    /// The number.
    pub at: f64,
    /// Its short text.
    pub text: String,
}

/// The most marks of an axis.
const MAX_TICKS: usize = 50;

/// From here on, a number with all its digits is too long for an axis.
const WITH_EXPONENT: f64 = 1e30;

/// A number with all its digits, up to two after the point.
pub fn exact(value: f64) -> String {
    let text = if value.fract() == 0.0 { format!("{value:.0}") } else { format!("{value:.2}") };
    with_separators(&text)
}

/// A number for an axis: `1.8M`, or `1.8e40`.
pub fn short(value: f64) -> String {
    if value.abs() >= WITH_EXPONENT {
        return format!("{:e}", three_digits(value));
    }
    let Some((unit, name)) = unit(value) else { return exact(value) };
    let text = part(value, unit);
    let is_round = !text.contains('.');
    let text = if is_round { &text } else { text.trim_end_matches('0').trim_end_matches('.') };
    format!("{text}{name}")
}

/// The number that [`short`] shows, for a table with no more digits than the picture.
pub fn rounded(value: f64) -> f64 {
    if value.abs() >= WITH_EXPONENT {
        return three_digits(value);
    }
    let (text, unit) = match unit(value) {
        Some((unit, _)) => (part(value, unit), unit),
        None => (format!("{value:.2}"), 1.0),
    };
    let number = text.parse::<f64>().unwrap_or(value) * unit;
    // A product such as 1.1 * 1e9 can have a small error, and it is always a whole number.
    if unit > 1.0 { number.round() } else { number }
}

fn three_digits(value: f64) -> f64 {
    // The largest floats would become infinite.
    let rounded = format!("{value:.2e}").parse().ok().filter(|rounded: &f64| rounded.is_finite());
    rounded.unwrap_or(value)
}

fn unit(value: f64) -> Option<(f64, &'static str)> {
    let units = [(1e9, 1e9, "B"), (1e6, 1e6, "M"), (1e4, 1e3, "k")];
    let (_, unit, name) = units.into_iter().find(|(from, ..)| value.abs() >= *from)?;
    Some((unit, name))
}

/// Three digits, so that 1.06M and 1.02M do not look the same.
fn part(value: f64, unit: f64) -> String {
    let part = value / unit;
    let digits = if part.abs() < 9.995 { 2 } else { usize::from(part.abs() < 99.95) };
    format!("{part:.digits$}")
}

/// Adds separators to the digits: `31500` becomes `31,500`.
pub fn with_separators(number: &str) -> String {
    let (sign, rest) = number.strip_prefix('-').map_or(("", number), |rest| ("-", rest));
    let (whole, fraction) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
    let mut out = String::from(sign);
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out + fraction
}

/// A distance of 1, 2 or 5 times a power of ten that gives at most `count` steps.
pub fn round_step(size: f64, count: usize) -> f64 {
    let rough = size / count.max(1) as f64;
    let power = 10_f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().find(|s| s * power >= rough * 0.999);
    step.unwrap_or(10.0) * power
}

/// Round numbers from `min` to `max`.
pub fn numbers(min: f64, max: f64, count: usize) -> Vec<Tick> {
    if max <= min || !(max - min).is_finite() {
        return vec![Tick { at: min, text: short(min) }];
    }
    let step = round_step(max - min, count);
    let first = (min / step - 1e-9).ceil() as i64;
    let last = (max / step + 1e-9).floor() as i64;
    let tick = |i: i64| {
        let at = i as f64 * step;
        Tick { at, text: short(at) }
    };
    (first..=last).take(MAX_TICKS).map(tick).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_round() {
        let texts = |ticks: Vec<Tick>| ticks.into_iter().map(|t| t.text).collect::<Vec<_>>();
        assert_eq!(texts(numbers(0.0, 930.0, 5)), ["0", "200", "400", "600", "800"]);
        assert_eq!(texts(numbers(-3.0, 4.0, 4)), ["-2", "0", "2", "4"]);
        assert_eq!(texts(numbers(5.0, 5.0, 4)), ["5"]);
    }

    #[test]
    fn a_very_large_number_has_an_exponent() {
        assert_eq!([1.234e40, -1e308].map(short), ["1.23e40", "-1e308"]);
        assert_eq!(rounded(1.234e40), 1.23e40);
        assert!(rounded(f64::MAX).is_finite());
        assert_eq!(short(1.5e12), "1500B");
    }
}
