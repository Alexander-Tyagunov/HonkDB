//! Vectors of notes: a program makes them with its own model, and a recall compares them.
//!
//! A record keeps one character for each number, from `-16` to `16`. The characters are the 33 of ASCII
//! that are no letter and no digit: a client chooses the numbers, and must not be able to write a
//! text or a key there that a reader of the record understands. The length does not matter for the angle
//! between two vectors, so nothing else is there. In our measurement the right notes were the same as
//! with 32-bit numbers, see `docs/memory.md`.

use std::sync::Arc;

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
        cosine((&self.values, self.square), (&other.values, other.square))
    }
}

/// The numbers of two vectors, each with the sum of their squares.
fn cosine((a, square_a): (&[i8], i32), (b, square_b): (&[i8], i32)) -> Option<f32> {
    let length = || (square_a as f32 * square_b as f32).sqrt();
    (a.len() == b.len()).then(|| dot(a, b) as f32 / length())
}

/// The notes of one [`Block`].
const NOTES: usize = 64;

/// The vectors of all notes in memory. They are side by side, because a question reads each one, and the
/// processor then has the next one ready. A clone shares the blocks.
#[derive(Clone, Default)]
pub(super) struct Vectors {
    blocks: Vec<Arc<Block>>,
    size: usize,
}

/// The vectors of some notes. A change of a note copies only its block.
#[derive(Clone, Default)]
struct Block {
    places: Vec<Option<Place>>,
    values: Vec<i8>,
}

/// Where a vector is in its block.
#[derive(Clone, Copy)]
struct Place {
    /// The number of its model.
    model: u32,
    from: usize,
    count: usize,
    square: i32,
}

impl Block {
    fn values(&self, place: &Place) -> &[i8] {
        &self.values[place.from..][..place.count]
    }
}

impl Vectors {
    /// Adds the vector of a note that has none.
    pub(super) fn add(&mut self, slot: usize, model: u32, numbers: &Numbers) {
        let at = slot / NOTES;
        if self.blocks.len() <= at {
            self.blocks.resize_with(at + 1, Arc::default);
        }
        let block = Arc::make_mut(&mut self.blocks[at]);
        block.places.resize(NOTES, None);
        let (from, count) = (block.values.len(), numbers.values.len());
        block.places[slot % NOTES] = Some(Place { model, from, count, square: numbers.square });
        block.values.extend(&numbers.values);
        self.size += count + size_of::<Option<Place>>();
    }

    /// Removes the vector of a note, also its numbers.
    pub(super) fn remove(&mut self, slot: usize) {
        let Some(shared) = self.blocks.get_mut(slot / NOTES) else { return };
        let Some(Some(gone)) = shared.places.get(slot % NOTES).copied() else { return };
        let block = Arc::make_mut(shared);
        block.values.drain(gone.from..gone.from + gone.count);
        block.places[slot % NOTES] = None;
        for place in block.places.iter_mut().flatten().filter(|place| place.from > gone.from) {
            place.from -= gone.count;
        }
        self.size -= gone.count + size_of::<Option<Place>>();
    }

    /// The same as [`Numbers::cosine`] for the vector of a note, when it is of this model.
    pub(super) fn cosine(&self, slot: usize, model: u32, asked: &Numbers) -> Option<f32> {
        let block = self.blocks.get(slot / NOTES)?;
        let place = block.places.get(slot % NOTES)?.as_ref()?;
        let numbers = (place.model == model).then(|| block.values(place))?;
        cosine((&asked.values, asked.square), (numbers, place.square))
    }

    /// The bytes in memory, nearly.
    pub(super) fn size(&self) -> usize {
        self.size
    }
}

/// The sum of the products. It is at most 4,096 * 16 * 16, so it always has a place. A check of each step, or
/// another form of this loop, would keep the compiler from the vector unit of the processor.
fn dot(a: &[i8], b: &[i8]) -> i32 {
    let mut sums = [0_i32; 8];
    let ((a, rest_a), (b, rest_b)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (a, b) in a.iter().zip(b) {
        for i in 0..8 {
            sums[i] = sums[i].wrapping_add(i32::from(a[i]) * i32::from(b[i]));
        }
    }
    let rest = rest_a.iter().zip(rest_b).map(|(a, b)| i32::from(*a) * i32::from(*b));
    sums.into_iter().chain(rest).fold(0, i32::wrapping_add)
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
