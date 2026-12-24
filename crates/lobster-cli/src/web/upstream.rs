//! The connection to `lobster serve`. All requests with a token go through this module.
//!
//! The address comes only from the start of the program. A redirect is an error.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use hyper::StatusCode;
use hyper::body::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::OwnedSemaphorePermit;
use zeroize::Zeroizing;

use super::identity::{Server, Stream};
use super::memory::Memory;
use super::secret::ServerToken;
use crate::serve::limits::MAX_RESPONSE;

const MAX_HEAD: usize = 16 << 10;
/// The answer of the server can have a little more than the rows.
const MOST: usize = MAX_RESPONSE + (64 << 10);
const CONNECT_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// It is longer than a query can take.
const ANSWER_TIME: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 45 });
/// The server closes a connection after 10 seconds without a request.
const IDLE: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 5000 });
const MOST_IDLE: usize = 16;

/// A request that the web server can send. There are no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Only an admin can see the metrics, so the answer 403 shows a good token without this role.
    Look,
    Describe,
    Query,
    Write,
    History,
}

impl Call {
    fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Look => ("GET", "/metrics"),
            Self::Describe => ("GET", "/v1/describe"),
            Self::Query => ("POST", "/v1/query"),
            Self::Write => ("POST", "/v1/write"),
            Self::History => ("POST", "/v1/history"),
        }
    }
}

/// What the server answered.
pub struct Answer {
    pub status: StatusCode,
    pub body: Bytes,
    /// The seconds until the next try, from an answer 429.
    pub wait: Option<u32>,
    /// The place of the body in the memory.
    pub held: OwnedSemaphorePermit,
}

pub struct Upstream {
    server: Server,
    idle: Mutex<Vec<(Stream, Instant)>>,
}

impl Upstream {
    pub fn new(server: Server) -> Self {
        Self { server, idle: Mutex::default() }
    }

    fn idle(&self) -> Option<Stream> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        idle.retain(|(_, since)| since.elapsed() < IDLE);
        idle.pop().map(|(stream, _)| stream)
    }

    /// Sends one request. The error has no text from the server and no token.
    ///
    /// `may_go` runs directly before the first byte. When it returns `false`, nothing goes out, and
    /// the result is `None`: a session can end while a connection opens.
    pub async fn send(
        &self,
        call: Call,
        token: &ServerToken,
        body: &[u8],
        memory: &Memory,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        // The server can close an old connection at each moment. Then nobody knows if it did a
        // write, so a write gets a new connection and is never sent two times.
        let old = if call == Call::Write { None } else { self.idle() };
        if let Some(stream) = old
            && let Ok(answer) = self.exchange(stream, call, token, body, memory, may_go).await
        {
            return Ok(answer);
        }
        let stream = tokio::time::timeout(CONNECT_TIME, self.server.connect());
        let stream = stream.await.context("the database server does not answer")??;
        self.exchange(stream, call, token, body, memory, may_go).await
    }

    async fn exchange(
        &self,
        mut stream: Stream,
        call: Call,
        token: &ServerToken,
        body: &[u8],
        memory: &Memory,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        if !may_go() {
            return Ok(None);
        }
        let work = async {
            let (method, path) = call.address();
            let head = Zeroizing::new(format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                token.expose(),
                body.len()
            ));
            stream.write_all(head.as_bytes()).await?;
            stream.write_all(body).await?;
            stream.flush().await?;
            read(&mut stream, memory).await
        };
        let work = tokio::time::timeout(ANSWER_TIME, work).await;
        let (answer, stays_open) = work.context("the database server is too slow")??;
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        if stays_open && idle.len() < MOST_IDLE {
            idle.push((stream, Instant::now()));
        }
        Ok(Some(answer))
    }
}

/// Reads one answer. It accepts only the form that `lobster serve` sends.
async fn read(stream: &mut Stream, memory: &Memory) -> Result<(Answer, bool)> {
    let mut bytes = Vec::with_capacity(4096);
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            break end;
        }
        if bytes.len() > MAX_HEAD || stream.read_buf(&mut bytes).await? == 0 {
            bail!("the database server sent no complete answer");
        }
    };
    let head = std::str::from_utf8(&bytes[..end]).context("the answer is not HTTP")?;
    let Head { status, size, stays_open, wait } = parse(head)?;
    let mut body = bytes.split_off(end + 4);
    if body.len() > size {
        bail!("the answer is longer than its length");
    }
    let held = memory.answer(size).await.context("the web server is busy")?;
    body.reserve_exact(size - body.len());
    let mut rest = stream.take((size - body.len()) as u64);
    while body.len() < size {
        if rest.read_buf(&mut body).await? == 0 {
            bail!("the answer is shorter than its length");
        }
    }
    Ok((Answer { status, body: body.into(), wait, held }, stays_open))
}

#[derive(Debug, PartialEq)]
struct Head {
    status: StatusCode,
    /// The length of the body.
    size: usize,
    stays_open: bool,
    wait: Option<u32>,
}

fn parse(head: &str) -> Result<Head> {
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|line| line.strip_prefix("HTTP/1.1 ")?.get(..3));
    let status = StatusCode::from_bytes(status.context("the answer is not HTTP/1.1")?.as_bytes())?;
    if status.is_informational() || status.is_redirection() {
        bail!("the database server answered {status}, which it never does");
    }
    let (mut size, mut stays_open, mut wait) = (None, true, None);
    for line in lines {
        let (name, value) = line.split_once(':').context("a header has no value")?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            let is_number = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            if size.is_some() || !is_number {
                bail!("the answer has a wrong length");
            }
            size = Some(value.parse().ok().filter(|size| *size <= MOST));
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            bail!("the answer has no length");
        } else if name.eq_ignore_ascii_case("connection") {
            stays_open = !value.eq_ignore_ascii_case("close");
        } else if name.eq_ignore_ascii_case("retry-after") {
            wait = value.parse().ok();
        }
    }
    let size = size.context("the answer has no length")?.context("the answer is too large")?;
    Ok(Head { status, size, stays_open, wait })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// WEB-19
    #[test]
    fn only_a_plain_answer_with_one_length_is_good() {
        let good = parse("HTTP/1.1 200 OK\r\nContent-Length: 7\r\nX: y").unwrap();
        let expected = Head { status: StatusCode::OK, size: 7, stays_open: true, wait: None };
        assert_eq!(good, expected);
        let large = format!("HTTP/1.1 200 OK\r\ncontent-length: {}", MOST + 1);
        for wrong in [
            "",
            "HTTP/1.0 200 OK\r\ncontent-length: 1",
            "HTTP/1.1 200 OK",
            "HTTP/1.1 100 Continue\r\ncontent-length: 0",
            "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://x\r\ncontent-length: 0",
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\ncontent-length: 2",
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\ntransfer-encoding: chunked",
            "HTTP/1.1 200 OK\r\ncontent-length: +1",
            "HTTP/1.1 200 OK\r\ncontent-length: 99999999999999999999999",
            "HTTP/1.1 é",
            &large,
        ] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }
}
