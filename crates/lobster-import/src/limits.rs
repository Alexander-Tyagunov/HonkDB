//! How much one file can need.
//!
//! The usual limits are for the own files of a person. A server that reads the files of other people
//! needs smaller ones, and sets them one time for its process.

use std::sync::OnceLock;

/// The most that a file can have.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The bytes of the file.
    pub file: u64,
    /// The bytes of an Excel file after it is unpacked.
    pub unpacked: u64,
    /// The cells of all tabs, also the empty ones.
    pub cells: usize,
    /// The bytes of text in the cells of an Excel file.
    pub text: usize,
}

const USUAL: Limits =
    Limits { file: 256 << 20, unpacked: 2 << 30, cells: 50_000_000, text: 1 << 30 };

static LIMITS: OnceLock<Limits> = OnceLock::new();

impl Limits {
    /// Sets the limits of this process. Only the first call has an effect, and it must come before
    /// the first file.
    pub fn set(self) {
        let _ = LIMITS.set(self);
    }

    pub(crate) fn now() -> Self {
        LIMITS.get().copied().unwrap_or(USUAL)
    }
}
