//! An answer that keeps its part of the memory until the client has it.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use hyper::body::{Body, Bytes, Frame, SizeHint};

use super::export::Lines;
use super::io::WRITE_TIME;

/// The library takes the next part only when the client has almost all of the earlier ones. With
/// one large part, it would copy all of it, and the place would be free too early.
const PART: usize = 32 << 10;

/// `P` is the place in the memory.
pub struct Held<P> {
    rest: Bytes,
    place: Option<P>,
    end: Instant,
    /// More parts come from a query that still runs.
    lines: Option<Lines>,
}

impl<P> Held<P> {
    pub fn new(body: Bytes, place: Option<P>) -> Self {
        Self { rest: body, place, end: Instant::now() + WRITE_TIME, lines: None }
    }

    pub fn lines(lines: Lines) -> Self {
        Self { lines: Some(lines), ..Self::new(Bytes::new(), None) }
    }
}

impl<P: Unpin> Body for Held<P> {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        if let Some(lines) = &mut self.lines {
            if let Some(first) = lines.first.take() {
                return Poll::Ready(Some(Ok(Frame::data(first))));
            }
            // An error is a line too, so only the first part can be something else.
            return lines.parts.poll_recv(context).map(|part| {
                part.map(|part| part.map(Frame::data).map_err(|_| io::ErrorKind::Other.into()))
            });
        }
        if self.rest.is_empty() {
            return Poll::Ready(None);
        }
        // A client that takes a little at a time must not keep the place.
        if Instant::now() > self.end {
            return Poll::Ready(Some(Err(io::ErrorKind::TimedOut.into())));
        }
        let size = self.rest.len().min(PART);
        let part = self.rest.split_to(size);
        if self.rest.is_empty() {
            self.place = None;
        }
        Poll::Ready(Some(Ok(Frame::data(part))))
    }

    fn is_end_stream(&self) -> bool {
        self.rest.is_empty() && self.lines.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        match self.lines {
            Some(_) => SizeHint::default(),
            None => SizeHint::with_exact(self.rest.len() as u64),
        }
    }
}
