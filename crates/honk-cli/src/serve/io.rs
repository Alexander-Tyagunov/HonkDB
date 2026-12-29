//! A stream that closes when the client does not take a response in time.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Sleep, sleep};

/// For one complete response. A client that reads one byte at a time gets no more time.
pub const WRITE_TIME: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 120 });

/// The time for a client on Windows to close its side after the last answer.
#[cfg(windows)]
const CLOSE_TIME: Duration = Duration::from_secs(1);

pub struct Timed<S> {
    stream: S,
    /// Runs from the first write that must wait until all data is out.
    limit: Option<Pin<Box<Sleep>>>,
    /// Runs from the end of the last answer.
    #[cfg(windows)]
    close: Option<Pin<Box<Sleep>>>,
}

impl<S> Timed<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            limit: None,
            #[cfg(windows)]
            close: None,
        }
    }

    fn check<T>(
        &mut self,
        result: Poll<io::Result<T>>,
        context: &mut Context<'_>,
    ) -> Poll<io::Result<T>> {
        if result.is_pending() {
            let limit = self.limit.get_or_insert_with(|| Box::pin(sleep(WRITE_TIME)));
            ready!(limit.as_mut().poll(context));
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        result
    }
}

#[cfg(windows)]
impl<S: AsyncRead + Unpin> Timed<S> {
    /// Reads and forgets what the client still sends, for a short time. When a program on Windows closes a
    /// connection with bytes that it did not read, the other side loses the answer too. So a client with
    /// a too large request would get no reason.
    fn poll_rest(&mut self, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let Some(close) = &mut self.close else { return Poll::Ready(Ok(())) };
        if close.as_mut().poll(context).is_ready() {
            return Poll::Ready(Ok(()));
        }
        let mut rest = [0; 4096];
        loop {
            let mut rest = ReadBuf::new(&mut rest);
            let result = ready!(Pin::new(&mut self.stream).poll_read(context, &mut rest));
            if result.is_err() || rest.filled().is_empty() {
                return Poll::Ready(Ok(()));
            }
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Timed<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Timed<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(context, bytes);
        self.check(result, context)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.stream).poll_flush(context);
        if result.is_ready() {
            self.limit = None;
        }
        self.check(result, context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        #[cfg(windows)]
        if self.close.is_some() {
            return self.poll_rest(context);
        }
        let result = Pin::new(&mut self.stream).poll_shutdown(context);
        let result = self.check(result, context);
        #[cfg(windows)]
        if matches!(result, Poll::Ready(Ok(()))) {
            self.close = Some(Box::pin(sleep(CLOSE_TIME)));
            return self.poll_rest(context);
        }
        result
    }
}
