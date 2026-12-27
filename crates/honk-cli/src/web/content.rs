//! The body of an answer: bytes in the memory, or a file without a name.

use std::fs::File;
use std::io::{self, Read};
use std::pin::Pin;
use std::task::{Context, Poll};

use hyper::body::{Body, Bytes, Frame, SizeHint};
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::mpsc::{Receiver, channel};

use super::sessions::End;
use super::upload::Turn;
use crate::serve::held::Held;

const PART: usize = 64 << 10;

/// A file that goes to the browser. The place of the person is free after it.
pub struct Download {
    pub file: File,
    pub size: u64,
    pub turn: Turn,
    /// The rest of the file does not go out after the end of the session.
    pub end: End,
}

/// What an answer keeps until the browser has all of it: its memory, and for a file of a record the
/// turn of the person, without the place that other people wait for. The box keeps each reply small.
pub type Hold = Box<(OwnedSemaphorePermit, Option<Turn>)>;

pub enum Content {
    Held {
        held: Held<Hold>,
        /// The session of a file of a record. Its rest does not go out after the end either.
        end: Option<End>,
    },
    File {
        parts: Receiver<io::Result<Bytes>>,
        left: u64,
    },
}

/// This error ends the connection, so nobody takes a part for the whole file.
fn over() -> io::Error {
    io::Error::other("the session is over")
}

impl Content {
    /// Reads the file in a thread that can wait. It ends when the browser goes away, or when the
    /// connection ends because the browser takes nothing.
    pub fn file(download: Download) -> Self {
        let (sender, parts) = channel(2);
        let Download { mut file, size, turn, end } = download;
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            loop {
                let mut part = vec![0; PART];
                let read = file.read(&mut part);
                let part = match read {
                    Ok(1..) if end.is_over() => Err(over()),
                    Ok(0) => return,
                    Ok(size) => {
                        part.truncate(size);
                        Ok(part.into())
                    }
                    Err(error) => Err(error),
                };
                let is_end = part.is_err();
                if sender.blocking_send(part).is_err() || is_end {
                    return;
                }
            }
        });
        Self::File { parts, left: size }
    }
}

impl Body for Content {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        match self.get_mut() {
            Self::Held { held, end: Some(end) } if end.is_over() && !held.is_end_stream() => {
                Poll::Ready(Some(Err(over())))
            }
            Self::Held { held, .. } => Pin::new(held).poll_frame(context),
            Self::File { parts, left } => parts.poll_recv(context).map(|part| {
                part.map(|part| {
                    part.map(|part| {
                        *left = left.saturating_sub(part.len() as u64);
                        Frame::data(part)
                    })
                })
            }),
        }
    }

    fn is_end_stream(&self) -> bool {
        match self {
            Self::Held { held, .. } => held.is_end_stream(),
            Self::File { left, .. } => *left == 0,
        }
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            Self::Held { held, .. } => held.size_hint(),
            Self::File { left, .. } => SizeHint::with_exact(*left),
        }
    }
}
