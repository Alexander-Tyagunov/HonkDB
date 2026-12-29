//! What the tests of the web app need from Unix, for Windows. A socket is the one of
//! [`crate::serve::socket`], and rights do nothing.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs::{self, Permissions};
use std::future::poll_fn;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf, ReadHalf, WriteHalf, split};
use tokio::net::TcpStream;

use crate::serve::socket::{Socket, connect};

pub trait PermissionsExt {
    fn from_mode(mode: u32) -> Self;
}

impl PermissionsExt for Permissions {
    fn from_mode(_: u32) -> Self {
        fs::metadata(".").unwrap().permissions()
    }
}

pub struct UnixListener(Socket);

impl UnixListener {
    /// `path` has the name of the socket at its end.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        Socket::take(path.as_ref().parent().unwrap()).map(Self).map_err(io::Error::other)
    }

    pub async fn accept(&self) -> io::Result<(UnixStream, ())> {
        poll_fn(|context| self.0.poll_accept(context)).await.map(|stream| (UnixStream(stream), ()))
    }
}

pub struct UnixStream(TcpStream);

impl UnixStream {
    pub async fn connect(path: impl AsRef<Path>) -> io::Result<Self> {
        connect(path.as_ref().parent().unwrap()).await.map(Self).map_err(io::Error::other)
    }

    pub fn into_split(self) -> (ReadHalf<Self>, WriteHalf<Self>) {
        split(self)
    }
}

impl AsyncRead for UnixStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, buffer)
    }
}

impl AsyncWrite for UnixStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}
