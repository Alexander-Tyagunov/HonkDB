//! The lines of an export, for a reader that is not `async`.

use std::io::{self, BufRead, Read};
use std::time::Duration;

use anyhow::Error;
use hyper::body::Bytes;
use tokio::runtime::Handle;

use crate::web::chunks::Chunks;
use crate::web::identity::Stream;

/// A server that is still at work sends a part of an export in this time.
const PART_TIME: Duration = Duration::from_secs(45);
/// A row of the server has at most 8 MiB, and a sign of it can need two in JSON.
const MOST_LINE: usize = 20 << 20;

/// `explain` can give a better reason for a connection that ended.
pub struct Lines<F> {
    runtime: Handle,
    explain: F,
    chunks: Chunks<Stream>,
    part: Bytes,
    /// The bytes that may still come.
    left: u64,
}

impl<F: FnMut(Error) -> Error> Lines<F> {
    pub fn new(runtime: Handle, chunks: Chunks<Stream>, most: Option<u64>, explain: F) -> Self {
        Self { runtime, explain, chunks, part: Bytes::new(), left: most.unwrap_or(u64::MAX) }
    }
}

impl<F: FnMut(Error) -> Error> BufRead for Lines<F> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.part.is_empty() {
            let next = self.chunks.next();
            let next = self.runtime.block_on(async { tokio::time::timeout(PART_TIME, next).await });
            let next = next.map_err(|_| io::Error::other("the database server is too slow"))?;
            match next.map_err(|error| io::Error::other((self.explain)(error)))? {
                Some(part) => self.part = part,
                None => return Ok(&[]),
            }
            let after = self.left.checked_sub(self.part.len() as u64);
            self.left = after.ok_or_else(|| {
                io::Error::other("there are too many data for --step. Select fewer rows or fields")
            })?;
        }
        Ok(&self.part)
    }

    fn consume(&mut self, count: usize) {
        self.part = self.part.split_off(count);
    }

    fn read_line(&mut self, text: &mut String) -> io::Result<usize> {
        let mut line = Vec::new();
        loop {
            let part = self.fill_buf()?;
            if part.is_empty() {
                break;
            }
            let end = part.iter().position(|byte| *byte == b'\n').map(|end| end + 1);
            let size = end.unwrap_or(part.len());
            line.extend_from_slice(&part[..size]);
            self.consume(size);
            if line.len() > MOST_LINE {
                return Err(io::Error::other("the database server sent a line without an end"));
            }
            if end.is_some() {
                break;
            }
        }
        let line = String::from_utf8(line).map_err(io::Error::other)?;
        text.push_str(&line);
        Ok(line.len())
    }
}

impl<F: FnMut(Error) -> Error> Read for Lines<F> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let size = self.fill_buf()?.read(out)?;
        self.consume(size);
        Ok(size)
    }
}
