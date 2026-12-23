//! An answer that keeps its part of the memory until the client has it.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use hyper::body::{Body, Bytes, Frame, SizeHint};
use tokio::sync::OwnedSemaphorePermit;

use super::io::WRITE_TIME;

/// The library takes the next part only when the client has almost all of the earlier ones. With
/// one large part, it would copy all of it, and the place would be free too early.
const PART: usize = 32 << 10;

pub struct Held {
    rest: Bytes,
    place: Option<OwnedSemaphorePermit>,
    end: Instant,
}

impl Held {
    pub fn new(body: Bytes, place: Option<OwnedSemaphorePermit>) -> Self {
        Self { rest: body, place, end: Instant::now() + WRITE_TIME }
    }
}

impl Body for Held {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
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
        self.rest.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.rest.len() as u64)
    }
}
