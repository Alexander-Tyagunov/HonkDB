//! Turns a short English text into numbers for its meaning, on this computer.
//!
//! The model is [all-MiniLM-L6-v2](https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2), a
//! BERT with six layers, under the Apache License 2.0. `scripts/meaning-model.py` made our file from
//! it, with 8 bits for each weight. The code that runs it is here, so there is no other library.

mod model;
mod tokens;

use std::sync::OnceLock;

use model::Model;
use tokens::Vocabulary;

/// The name of the model. Compare only numbers of the same model.
pub const MODEL: &str = "all-MiniLM-L6-v2";

/// The most parts of a text that the model reads: it learned from texts of this length. A part is a word,
/// or a piece of a rare word. The time grows with them.
const MAX_TOKENS: usize = 128;

static FILE: &[u8] = include_bytes!("model.bin");

/// The meaning of a text as 384 numbers, with the length 1. The cosine of two of them says how near two
/// texts are.
///
/// The model knows only English. The result is `None` when the text has no letters, or when most of them
/// are not Latin ones, because its numbers would say nothing.
#[must_use]
pub fn meaning(text: &str) -> Option<Vec<f32>> {
    static READY: OnceLock<(Model, Vocabulary)> = OnceLock::new();
    if !tokens::is_latin(text) {
        return None;
    }
    let (model, vocabulary) = READY.get_or_init(|| {
        let (model, names) = Model::read(FILE);
        (model, Vocabulary::read(names))
    });
    Some(model.meaning(&vocabulary.tokens(text, MAX_TOKENS)))
}
