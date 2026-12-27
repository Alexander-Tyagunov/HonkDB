//! Files with a limit for their size. A writer stops at the limit, and does not fill the memory first.

use std::fmt;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lobster_core::InputError;

use crate::Result;

/// The most bytes of a file of a chart. The largest table with usual names has about half of it.
pub const MAX_FILE: usize = 8 << 20;
/// The most bytes of a file with one place for each record.
pub const MAX_RECORDS_FILE: usize = 64 << 20;

/// The answer in place of a file with more than `most` bytes.
pub fn too_large(most: usize) -> InputError {
    let limit = match most >> 20 {
        0 => format!("{} KiB", most >> 10),
        size => format!("{size} MiB"),
    };
    InputError::new(format!("the chart is too large: it needs more than {limit}"))
        .hint("show fewer groups, or select a field with shorter names")
}

/// A text that grows only to its limit. After that it takes nothing more, and gives an error at its
/// end, so each writer can stop between two of its parts.
pub(crate) struct Text {
    text: String,
    most: usize,
    is_full: bool,
}

impl Text {
    pub(crate) fn new(most: usize) -> Self {
        Self { text: String::new(), most, is_full: false }
    }

    pub(crate) fn push_str(&mut self, part: &str) {
        let size = self.text.len() + part.len();
        if self.is_full || size > self.most {
            self.is_full = true;
            return;
        }
        if size > self.text.capacity() {
            // A string alone would reserve up to two times the limit.
            let next = (self.text.capacity() * 2).clamp(size, self.most);
            self.text.reserve_exact(next - self.text.len());
        }
        self.text.push_str(part);
    }

    pub(crate) fn push(&mut self, c: char) {
        self.push_str(c.encode_utf8(&mut [0; 4]));
    }

    pub(crate) fn is_full(&self) -> bool {
        self.is_full
    }

    pub(crate) fn finish(self) -> Result<String> {
        if self.is_full { Err(too_large(self.most)) } else { Ok(self.text) }
    }
}

impl fmt::Write for Text {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        self.push_str(part);
        if self.is_full { Err(fmt::Error) } else { Ok(()) }
    }
}

/// Counts the bytes on their way to `out`, and gives an error at the limit.
pub struct Limited<W> {
    out: W,
    count: usize,
    most: usize,
    is_full: Arc<AtomicBool>,
}

impl<W: Write> Limited<W> {
    /// Permits `most` bytes.
    pub fn new(out: W, most: usize) -> Self {
        Self { out, count: 0, most, is_full: Arc::default() }
    }

    /// The bytes until now.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Says later if there were too many bytes, also when another writer owns this one.
    pub(crate) fn full(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.is_full)
    }
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.most - self.count {
            self.is_full.store(true, Ordering::Relaxed);
            return Err(io::Error::other("the file is too large"));
        }
        let count = self.out.write(bytes)?;
        self.count += count;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_stops_at_its_limit_and_reserves_no_more() {
        let mut text = Text::new(1_000);
        for _ in 0..100 {
            text.push_str("0123456789");
        }
        assert!(!text.is_full() && text.text.capacity() <= 1_000);
        text.push('x');
        // A shorter part must not come after a missing one.
        text.push_str("");
        assert_eq!(text.text.len(), 1_000);
        assert!(text.finish().is_err());
    }

    #[test]
    fn a_writer_takes_exactly_its_bytes() {
        let mut out = Limited::new(Vec::new(), 4);
        assert!(out.write_all(b"abcd").is_ok() && out.write_all(b"").is_ok());
        assert!(out.write_all(b"e").is_err() && out.is_full.load(Ordering::Relaxed));
        assert_eq!((out.count(), out.out.as_slice()), (4, &b"abcd"[..]));
    }
}
