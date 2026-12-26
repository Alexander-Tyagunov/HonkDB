//! Vectors of notes: a program makes them with its own model, and a recall compares them.
//!
//! A record keeps one character for each number, from `-16` to `16`. The characters are the 33 of ASCII
//! that are no letter and no digit: a client chooses the numbers, and must not be able to write a
//! text or a key there that a reader of the record understands. The length does not matter for the angle
//! between two vectors, so nothing else is there. In our measurement the right notes were the same as
//! with 32-bit numbers, see `docs/memory.md`.

use crate::Result;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};

/// The most numbers of a vector.
const MAX_NUMBERS: usize = 4_096;
/// The most bytes of the name of a model.
pub(super) const MAX_MODEL: usize = 100;
/// The largest number in a record.
const LARGEST: i8 = 16;
/// The characters from the smallest number to the largest one.
const SIGNS: &[u8; 33] = b" !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

/// The meaning of a text as numbers. The database has no model, so the client makes them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vector {
    /// The name of the model. Only vectors of the same model and with as many numbers are compared.
    pub model: String,
    /// The numbers. Their length as a vector does not matter.
    pub values: Vec<f32>,
}

impl Vector {
    /// The numbers as a record keeps them.
    pub(super) fn to_text(&self) -> std::result::Result<String, InputError> {
        let error = |what: String| Err(InputError::new(what).code(ErrorCode::InvalidValue));
        let model = &self.model;
        if model.trim().is_empty() || model.len() > MAX_MODEL || model.contains(char::is_control) {
            return error(format!("a vector needs the name of its model, up to {MAX_MODEL} bytes"));
        }
        if self.values.is_empty() || self.values.len() > MAX_NUMBERS {
            return error(format!("a vector has from 1 to {MAX_NUMBERS} numbers"));
        }
        let largest = self.values.iter().fold(0.0_f32, |most, value| most.max(value.abs()));
        // A NaN is not in the largest number.
        if largest == 0.0 || !self.values.iter().all(|value| value.is_finite()) {
            return error("a vector needs a number that is not 0, and no infinite one".to_owned());
        }
        let sign = |value: &f32| {
            let small = (value / largest * f32::from(LARGEST)).round() as i8;
            char::from(SIGNS[usize::from(small.saturating_add(LARGEST) as u8).min(32)])
        };
        Ok(self.values.iter().map(sign).collect())
    }
}

/// The number of a character of [`SIGNS`]. The signs have three gaps, for the digits and the letters.
fn number(sign: u8) -> i8 {
    let after = |first: u8, gap: u8| if sign >= first { gap } else { 0 };
    let gaps = after(b':', 10) + after(b'[', 26) + after(b'{', 26);
    (sign.wrapping_sub(b' ' + gaps) as i8).wrapping_sub(LARGEST)
}

/// The numbers of a stored vector, ready for a comparison.
#[derive(Clone)]
pub(super) struct Numbers {
    values: Box<[i8]>,
    /// The sum of their squares.
    square: i32,
}

impl Numbers {
    /// Reads what [`Vector::to_text`] made.
    pub(super) fn read(text: &str) -> Result<Self> {
        // Without an early end, this is faster.
        let is_sign = |byte: u8| byte == b' ' || byte.is_ascii_punctuation();
        let is_valid = text.bytes().fold(true, |all, byte| all & is_sign(byte));
        if !is_valid || text.len() > MAX_NUMBERS {
            return Err(damaged_schema());
        }
        let values: Box<[i8]> = text.bytes().map(number).collect();
        let square = dot(&values, &values);
        if square == 0 {
            return Err(damaged_schema());
        }
        Ok(Self { values, square })
    }

    /// The cosine of the angle between two vectors, from -1 to 1, or `None` when one has more numbers.
    pub(super) fn cosine(&self, other: &Self) -> Option<f32> {
        (self.values.len() == other.values.len()).then(|| {
            let length = (self.square as f32 * other.square as f32).sqrt();
            dot(&self.values, &other.values) as f32 / length
        })
    }

    /// The bytes in memory.
    pub(super) fn size(&self) -> usize {
        size_of::<Self>() + self.values.len()
    }
}

/// The sum of the products.
fn dot(a: &[i8], b: &[i8]) -> i32 {
    /// A sum of so many products has a place in 16 bits, as each one is at most 16 * 16.
    const FIT: usize = 127;
    let (a, rest_a) = a.as_chunks::<16>();
    let (b, rest_b) = b.as_chunks::<16>();
    let mut all = 0;
    // 16 sums side by side let the compiler use the vector unit of the processor.
    for (a, b) in a.chunks(FIT).zip(b.chunks(FIT)) {
        let mut sums = [0_i16; 16];
        for (a, b) in a.iter().zip(b) {
            for i in 0..16 {
                sums[i] += i16::from(a[i]) * i16::from(b[i]);
            }
        }
        all += sums.iter().map(|sum| i32::from(*sum)).sum::<i32>();
    }
    let rest = rest_a.iter().zip(rest_b).map(|(a, b)| i32::from(*a) * i32::from(*b));
    all + rest.sum::<i32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(values: &[f32]) -> String {
        Vector { model: "m".into(), values: values.to_vec() }.to_text().unwrap()
    }

    fn cosine(a: &str, b: &str) -> Option<f32> {
        Numbers::read(a).ok()?.cosine(&Numbers::read(b).ok()?)
    }

    #[test]
    fn a_stored_vector_keeps_its_angle() {
        assert_eq!(text(&[1.0, -1.0, 0.0]), "~ :");
        // The length does not matter.
        assert_eq!(text(&[0.3, 0.4]), text(&[3e30, 4e30]));
        for (a, b, wanted) in [
            ([1.0, 0.0, 0.0], [0.0, 2.0, 0.0], 0.0),
            ([1.0, 2.0, 3.0], [-1.0, -2.0, -3.0], -1.0),
            ([1.0, 1.0, 0.0], [1.0, 0.0, 0.0], 0.707),
        ] {
            assert!((cosine(&text(&a), &text(&b)).unwrap() - wanted).abs() < 0.01);
        }
    }

    #[test]
    fn each_number_has_its_sign() {
        let numbers: Vec<f32> = (-16..=16).map(|number| number as f32).collect();
        let signs = text(&numbers);
        assert_eq!(signs.as_bytes(), SIGNS);
        assert!(signs.bytes().map(number).eq(-16..=16));
        assert!(!signs.contains(char::is_alphanumeric));
        assert!(cosine("a", "~").is_none() && cosine("7", "~").is_none());
    }

    #[test]
    fn a_wrong_vector_is_an_error() {
        let vector = |model: &str, values: Vec<f32>| Vector { model: model.into(), values };
        for wrong in [
            vector("", vec![1.0]),
            vector("m", vec![]),
            vector("m", vec![0.0, 0.0]),
            vector("m", vec![1.0, f32::NAN]),
            vector("m", vec![1.0, f32::INFINITY]),
            vector("m", vec![1.0; MAX_NUMBERS + 1]),
        ] {
            assert!(wrong.to_text().is_err());
        }
        assert!(cosine("~", "\u{1f}").is_none() && cosine(":", "~").is_none());
        assert!(cosine("~~", "~").is_none() && cosine("é", "~~").is_none());
    }
}
