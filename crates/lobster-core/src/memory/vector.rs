//! Vectors of notes: a program makes them with its own model, and a recall compares them.
//!
//! A record keeps one character for each number, from `-47` to `47` as `' '` to `'~'`. So a vector is
//! a text, and the comparison reads it without a copy. The length does not matter for the angle
//! between two vectors, so nothing else is there. In our measurement the right notes were the same as
//! with 32-bit numbers, see `docs/memory.md`.

use crate::Result;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};

/// The most numbers of a vector.
const MAX_NUMBERS: usize = 4_096;
/// The most bytes of the name of a model.
pub(super) const MAX_MODEL: usize = 100;
/// The largest number in a record, and the character of 0.
const LARGEST: f32 = 47.0;
const ZERO: u8 = b' ' + 47;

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
        let small =
            |value: &f32| ((value / largest * LARGEST).round() as i8).wrapping_add(ZERO as i8);
        Ok(self.values.iter().map(|value| char::from(small(value) as u8)).collect())
    }
}

/// Returns the cosine of the angle between two stored vectors, from -1 to 1. They have the same length.
pub(super) fn cosine(a: &str, b: &str) -> Result<f32> {
    let (mut dot, mut of_a, mut of_b) = (0_i32, 0_i32, 0_i32);
    // Without an early end, this is faster.
    let is_valid =
        |text: &str| text.bytes().fold(true, |all, byte| all & matches!(byte, b' '..=b'~'));
    if a.len() != b.len() || a.len() > MAX_NUMBERS || !is_valid(a) || !is_valid(b) {
        return Err(damaged_schema());
    }
    // Small numbers and blocks of one size let the compiler use the vector unit of the processor.
    let (a, rest_a) = a.as_bytes().as_chunks::<32>();
    let (b, rest_b) = b.as_bytes().as_chunks::<32>();
    let mut add = |a: &[u8], b: &[u8]| {
        for (a, b) in a.iter().zip(b) {
            let (a, b) = (i16::from(*a) - i16::from(ZERO), i16::from(*b) - i16::from(ZERO));
            dot += i32::from(a * b);
            of_a += i32::from(a * a);
            of_b += i32::from(b * b);
        }
    };
    a.iter().zip(b).for_each(|(a, b)| add(a, b));
    add(rest_a, rest_b);
    if of_a == 0 || of_b == 0 {
        return Err(damaged_schema());
    }
    Ok(dot as f32 / (of_a as f32 * of_b as f32).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(values: &[f32]) -> String {
        Vector { model: "m".into(), values: values.to_vec() }.to_text().unwrap()
    }

    #[test]
    fn a_stored_vector_keeps_its_angle() {
        assert_eq!(text(&[1.0, -1.0, 0.0]), "~ O");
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
        assert!(cosine("~", "\u{1f}").is_err() && cosine("O", "~").is_err());
        assert!(cosine("~~", "~").is_err() && cosine("é", "~~").is_err());
    }
}
