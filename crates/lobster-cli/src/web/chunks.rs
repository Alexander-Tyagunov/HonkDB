//! Reads a body whose length the server does not know at the start: parts with their size as a
//! hexadecimal number, and a part of the size 0 at the end (RFC 9112, section 7.1).
//!
//! It accepts only the form that `lobster serve` sends, without extensions and trailers.

use anyhow::{Context, Result, bail};
use hyper::body::Bytes;
use tokio::io::{AsyncRead, AsyncReadExt};

/// More than one row of an export, which has at most 8 MiB.
const MOST: usize = 16 << 20;
/// The digits of a size.
const DIGITS: usize = 8;
const READ: usize = 64 << 10;

pub struct Chunks<S> {
    stream: S,
    /// What arrived and is not used yet.
    rest: Vec<u8>,
    is_done: bool,
}

impl<S: AsyncRead + Unpin> Chunks<S> {
    /// `rest` has the bytes that arrived together with the head.
    pub fn new(stream: S, rest: Vec<u8>) -> Self {
        Self { stream, rest, is_done: false }
    }

    /// The next part, or `None` after the last one. A connection that ends early is an error.
    pub async fn next(&mut self) -> Result<Option<Bytes>> {
        if self.is_done {
            return Ok(None);
        }
        let line = loop {
            if let Some(end) = self.rest.windows(2).position(|part| part == b"\r\n") {
                break end;
            }
            if self.rest.len() > DIGITS + 2 {
                bail!("a part of the answer has no size");
            }
            self.read().await?;
        };
        let size = size(self.rest.get(..line).unwrap_or_default())?;
        let start = line + 2;
        let end = start + size;
        while self.rest.len() < end + 2 {
            self.read().await?;
        }
        if self.rest.get(end..end + 2) != Some(b"\r\n") {
            bail!("a part of the answer has a wrong size");
        }
        let mut part = std::mem::take(&mut self.rest);
        self.rest = part.split_off(end + 2);
        if size == 0 {
            self.is_done = true;
            if !self.rest.is_empty() {
                bail!("the answer has something after its end");
            }
            return Ok(None);
        }
        part.truncate(end);
        Ok(Some(Bytes::from(part).split_off(start)))
    }

    async fn read(&mut self) -> Result<()> {
        self.rest.reserve(READ);
        if self.stream.read_buf(&mut self.rest).await? == 0 {
            bail!("the answer is not complete");
        }
        Ok(())
    }
}

fn size(text: &[u8]) -> Result<usize> {
    let is_size = (1..=DIGITS).contains(&text.len()) && text.iter().all(u8::is_ascii_hexdigit);
    let text = std::str::from_utf8(text).ok().filter(|_| is_size);
    let size = usize::from_str_radix(text.context("a part of the answer has a wrong size")?, 16)?;
    if size > MOST {
        bail!("a part of the answer is too large");
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    async fn all(text: &str, first: usize) -> Result<String> {
        let (first, rest) = text.as_bytes().split_at(first.min(text.len()));
        let mut chunks = Chunks::new(rest, first.to_vec());
        let mut out = Vec::new();
        while let Some(part) = chunks.next().await? {
            out.extend_from_slice(&part);
        }
        Ok(String::from_utf8(out)?)
    }

    /// WEB-19
    #[tokio::test]
    async fn parts_can_arrive_at_any_place() {
        let text = "4\r\nab\r\n\r\nA\r\n0123456789\r\n0\r\n\r\n";
        for first in 0..=text.len() {
            assert_eq!(all(text, first).await.unwrap(), "ab\r\n0123456789", "{first}");
        }
    }

    /// WEB-19
    #[tokio::test]
    async fn another_form_is_an_error() {
        for wrong in [
            "",
            "2\r\nab",
            "2\r\nab\r\n",
            "2\r\nab\r\n0\r\n",
            "2\r\nabc\r\n0\r\n\r\n",
            "2;x=1\r\nab\r\n0\r\n\r\n",
            "+2\r\nab\r\n0\r\n\r\n",
            "\r\nab\r\n0\r\n\r\n",
            "0\r\nX: y\r\n\r\n",
            "0\r\n\r\nHTTP/1.1 200 OK",
            "ffffffff\r\nab",
            "0000000002\r\nab\r\n0\r\n\r\n",
        ] {
            for first in [0, wrong.len()] {
                assert!(all(wrong, first).await.is_err(), "{wrong:?}");
            }
        }
    }
}
