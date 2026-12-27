//! What a page costs: its blocks, its HTML, its work and its memory.
//!
//! A type and a few blocks can be a small request and a very large page: a default value counts for each
//! block, and an `each` runs for each item. So each number here has a limit, and nothing makes a page
//! before all four are known to be small enough.
//!
//! **The cost of a page is the sum of the costs of the documents on it**, one time for each place where a
//! document is shown. So the check of a version only adds numbers, and makes no page again.

use std::ops::ControlFlow;

use honk_core::InputError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::definition::wrong;

/// The most bytes of one page.
pub const MAX_PAGE: usize = 4 << 20;
/// The most blocks of a page, with the ones of the documents that it uses.
pub const MAX_BLOCKS: usize = 10_000;
/// The most work for a page. One step is a node of a template, or an item or a block that it goes
/// through.
pub const MAX_VISITS: usize = 2_000_000;
/// The most memory for the values of a page, and for the ones of a draft.
pub const MAX_VALUES: usize = 16 << 20;

/// The costs of a document or of a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cost {
    pub blocks: usize,
    /// The bytes of the HTML.
    pub bytes: usize,
    /// The steps to make the HTML.
    pub visits: usize,
    /// The memory for the values, see [`memory`].
    pub values: usize,
}

impl Cost {
    /// Both together. Each part of the sum is at most its limit, so it never becomes too large for a
    /// number.
    pub(crate) fn plus(self, other: Self) -> Result<Self, InputError> {
        let sum = Self {
            blocks: self.blocks.saturating_add(other.blocks),
            bytes: self.bytes.saturating_add(other.bytes),
            visits: self.visits.saturating_add(other.visits),
            values: self.values.saturating_add(other.values),
        };
        sum.check().map(|()| sum)
    }

    pub(crate) fn check(&self) -> Result<(), InputError> {
        let error = if self.blocks > MAX_BLOCKS {
            format!("a page has at most {MAX_BLOCKS} blocks, with the documents that it uses")
        } else if self.bytes > MAX_PAGE {
            format!("the page has more than {} MB", MAX_PAGE >> 20)
        } else if self.visits > MAX_VISITS {
            format!("the templates of the page need more than {MAX_VISITS} steps")
        } else if self.values > MAX_VALUES {
            return Err(too_many_values("page"));
        } else {
            return Ok(());
        };
        Err(wrong(error).hint("divide it into several pages"))
    }
}

pub(crate) fn too_many_values(what: &str) -> InputError {
    let error = format!("the values of the {what} need more than {} MB", MAX_VALUES >> 20);
    let hint = "divide it into several ones, and give the types shorter defaults";
    wrong(error).hint(hint)
}

/// The approximate bytes of a value in memory. Text needs about its length, but the shortest JSON needs
/// far more: `{"a":0}` has 7 bytes and needs about 600.
pub(crate) fn memory(value: &Json) -> usize {
    /// A value in a list, with the room that the list keeps for more.
    const VALUE: usize = 100;
    VALUE
        + match value {
            Json::String(text) => text.len(),
            Json::Array(list) => list.iter().map(memory).sum(),
            Json::Object(map) => memory_of(map),
            _ => 0,
        }
}

/// The same for the values of a block.
pub(crate) fn memory_of(values: &Map<String, Json>) -> usize {
    /// The smallest table of an object, and one name in it.
    const TABLE: usize = 300;
    const NAME: usize = 100;
    TABLE + values.iter().map(|(name, value)| NAME + name.len() + memory(value)).sum::<usize>()
}

/// The room of an answer with many documents. It ends when the next one would make the text too long, or
/// the answer too large for the memory.
pub(crate) struct Room {
    bytes: usize,
    memory: usize,
    is_empty: bool,
}

impl Room {
    pub(crate) fn new(bytes: usize) -> Self {
        // Some bytes for the end.
        Self { bytes: bytes.saturating_sub(500), memory: 4 * MAX_VALUES, is_empty: true }
    }

    /// Takes the room for one more. The first one always gets it: when it is too large alone, the error
    /// of the caller says how large it is.
    pub(crate) fn take(&mut self, line: &Json) -> ControlFlow<()> {
        let (bytes, memory) = (line.to_string().len() + 1, memory(line));
        if !self.is_empty && (bytes > self.bytes || memory > self.memory) {
            return ControlFlow::Break(());
        }
        self.is_empty = false;
        self.bytes = self.bytes.saturating_sub(bytes);
        self.memory = self.memory.saturating_sub(memory);
        ControlFlow::Continue(())
    }
}
