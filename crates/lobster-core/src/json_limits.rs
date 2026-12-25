//! The limits for a number in the text of a `json` value.
//!
//! The file keeps this text as it is, and other programs read it. Some of them fail at a number such as
//! `1e-9999999999999999999999`, or need much memory for it, and then they cannot read the record.

use crate::error::{ErrorCode, InputError};

/// Each 64-bit float is far inside.
const MAX_EXPONENT: u32 = 400;
/// All digits of a number, also the ones of its exponent.
const MAX_DIGITS: usize = 1000;

/// Refuses JSON with a number outside the limits. The text must be correct JSON.
pub(crate) fn check(json: &str) -> Result<(), InputError> {
    let mut rest = json.as_bytes();
    let starts = |byte: &u8| matches!(byte, b'"' | b'-' | b'0'..=b'9');
    while let Some(start) = rest.iter().position(starts) {
        rest = &rest[start..];
        let length = if rest[0] == b'"' {
            string_length(rest)
        } else {
            let is_part =
                |byte: &u8| matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E');
            let length = rest.iter().position(|byte| !is_part(byte)).unwrap_or(rest.len());
            check_number(&rest[..length])?;
            length
        };
        rest = &rest[length..];
    }
    Ok(())
}

fn check_number(number: &[u8]) -> Result<(), InputError> {
    if number.iter().filter(|byte| byte.is_ascii_digit()).count() > MAX_DIGITS {
        return Err(refused(format!("a number in a json value has more than {MAX_DIGITS} digits")));
    }
    let mut parts = number.splitn(2, |byte| matches!(byte, b'e' | b'E'));
    // Without the zeros in front, a longer exponent is always larger. So no number is too big to read.
    let digits = parts.nth(1).unwrap_or_default().iter().filter(|byte| byte.is_ascii_digit());
    let mut digits = digits.skip_while(|digit| **digit == b'0');
    let exponent = digits.try_fold(0, |sum, digit| {
        Some(sum * 10 + u32::from(digit - b'0')).filter(|sum| *sum <= MAX_EXPONENT)
    });
    exponent.map(|_| ()).ok_or_else(|| {
        let range = format!("-{MAX_EXPONENT} to {MAX_EXPONENT}");
        refused(format!("a number in a json value has an exponent outside {range}"))
    })
}

fn refused(message: String) -> InputError {
    InputError::new(message).code(ErrorCode::InvalidValue).hint("write it as a text, in quotes")
}

/// The number of bytes of the string at the start of the text, with both quotes.
fn string_length(text: &[u8]) -> usize {
    let mut at = 1;
    while let Some(found) = text.get(at..).unwrap_or_default().iter().position(is_mark) {
        at += found;
        if text[at] == b'"' {
            return at + 1;
        }
        at += 2;
    }
    text.len()
}

fn is_mark(byte: &u8) -> bool {
    matches!(byte, b'"' | b'\\')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_number_has_limits() {
        let zeros = |n: usize| "0".repeat(n);
        let nines = |n: usize| "9".repeat(n);
        let good = [
            "0".to_owned(),
            "-0".to_owned(),
            "1.50".to_owned(),
            "1e400".to_owned(),
            "1E+400".to_owned(),
            "-1.5e-400".to_owned(),
            "0e400".to_owned(),
            "1e0".to_owned(),
            format!("1e-{}400", zeros(900)),
            format!("1e{}", zeros(999)),
            nines(1000),
            format!("-0.{}", nines(999)),
        ];
        let bad = [
            "1e401".to_owned(),
            "1E+401".to_owned(),
            "-1.5e-401".to_owned(),
            "0e401".to_owned(),
            "1e-999999999".to_owned(),
            "1e-9999999999999999999999".to_owned(),
            "0e9999999999999999999999".to_owned(),
            // With an overflow of 32 or 64 bits, these exponents would be 1 and 0.
            "1e4294967297".to_owned(),
            "1e18446744073709551616".to_owned(),
            format!("1e-{}401", zeros(900)),
            format!("1e{}", zeros(1000)),
            nines(1001),
            format!("0.{}", nines(1000)),
        ];
        for (numbers, is_good) in [(&good[..], true), (&bad[..], false)] {
            for number in numbers {
                for json in [
                    number.clone(),
                    format!("[{number}]"),
                    format!(r#"{{"a\\":"\"","b":[1,{number} ,2]}}"#),
                    format!("[\"\\\\\",{number}\n]"),
                ] {
                    let result = check(&json);
                    assert_eq!(result.is_ok(), is_good, "{json:.100}");
                    if let Err(error) = result {
                        assert_eq!(error.code, ErrorCode::InvalidValue);
                        assert!(error.message.len() < 100, "{}", error.message);
                    }
                }
                // In a string, it is a text.
                let text = format!(r#"{{"{number}":"{number}","c":"\"{number}\\"}}"#);
                check(&text).unwrap();
            }
        }
    }

    #[test]
    fn a_wrong_text_is_no_panic() {
        for text in ["\"", "\"\\", "\"a\\\"", "-", "1e", "1e-", "e5", "1ee9", "1-2e+", "é1"] {
            let _ = check(text);
        }
    }
}
