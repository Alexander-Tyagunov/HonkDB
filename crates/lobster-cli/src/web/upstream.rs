//! The connection to `lobster serve`. All requests with a token go through this module.
//!
//! The address comes only from the start of the program. A redirect is an error.
//!
//! Each request has a new random value, and the answer must repeat it. So one person never gets the
//! answer to a request of another one, also when a connection has one answer too many.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use hyper::StatusCode;
use hyper::body::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::OwnedSemaphorePermit;
use zeroize::Zeroizing;

use super::chunks::Chunks;
use super::identity::{Server, Stream};
use super::memory::{Memory, Room};
use super::secret::ServerToken;
use crate::serve::limits::MAX_RESPONSE;
use crate::token::{hex, random};

const MAX_HEAD: usize = 16 << 10;
/// The answer of the server can have a little more than the rows.
const MOST: usize = MAX_RESPONSE + (64 << 10);
const CONNECT_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// It is longer than a query can take.
const ANSWER_TIME: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 45 });
/// A load is large, and it waits until earlier loads are done.
const LOAD_TIME: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 300 });
/// The server closes a connection after 10 seconds without a request.
const IDLE: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 5000 });
const MOST_IDLE: usize = 16;

/// A request that the web server can send. There are no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Describe,
    Query,
    Write,
    History,
    /// The limits of the server, and the rights of the token.
    Info,
    Schema,
    /// Many records in one transaction, as lines of JSON.
    Load,
    /// All rows of a query. Only [`Upstream::open`] can read its answer.
    Export,
}

impl Call {
    fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Describe => ("GET", "/v1/describe"),
            Self::Query => ("POST", "/v1/query"),
            Self::Write => ("POST", "/v1/write"),
            Self::History => ("POST", "/v1/history"),
            Self::Info => ("GET", "/v1/info"),
            Self::Schema => ("GET", "/v1/schema"),
            Self::Load => ("POST", "/v1/load"),
            Self::Export => ("POST", "/v1/export"),
        }
    }

    /// Nobody may send it two times on its own.
    pub fn is_write(self) -> bool {
        matches!(self, Self::Write | Self::Load)
    }

    fn kind(self) -> &'static str {
        if self == Self::Load { "application/x-ndjson" } else { "application/json" }
    }

    fn time(self) -> Duration {
        if self == Self::Load { LOAD_TIME } else { ANSWER_TIME }
    }
}

/// There was no memory for the answer of the server in time.
#[derive(Debug)]
pub struct Busy;

impl fmt::Display for Busy {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("there is no free memory for the answer")
    }
}

impl std::error::Error for Busy {}

/// What the server answered.
pub struct Answer {
    pub status: StatusCode,
    pub body: Bytes,
    /// The seconds until the next try, from an answer 429.
    pub wait: Option<u32>,
    /// The place of the body in the memory.
    pub held: OwnedSemaphorePermit,
}

/// The answer to an export.
pub enum Opened {
    Lines(Chunks<Stream>),
    /// The server refused it.
    Refused(Answer),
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
        room: Room<'_>,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        // The server can close an old connection at each moment. Then nobody knows if it did a
        // write, so a write gets a new connection and is never sent two times.
        let old = if call.is_write() { None } else { self.idle() };
        if let Some(stream) = old {
            let result = self.exchange(stream, call, token, body, room, may_go).await;
            // The server did its work, so the same request again would only wait a second time.
            if result.as_ref().err().is_none_or(|error| error.is::<Busy>()) {
                return result;
            }
        }
        self.exchange(self.connect().await?, call, token, body, room, may_go).await
    }

    /// Starts an export. The connection ends together with the result, and then the server stops too.
    pub async fn open(
        &self,
        token: &ServerToken,
        body: &[u8],
        memory: &Memory,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Opened>> {
        let mut stream = self.connect().await?;
        if !may_go() {
            return Ok(None);
        }
        let work = async {
            let check = hex(&random::<16>()?);
            self.write(&mut stream, Call::Export, token, &check, body).await?;
            let (head, rest) = read_head(&mut stream, &check).await?;
            match head.length {
                Length::Parts if head.status == StatusCode::OK => {
                    Ok(Opened::Lines(Chunks::new(stream, rest)))
                }
                _ => read_body(&mut stream, head, rest, memory.room(0)).await.map(Opened::Refused),
            }
        };
        let work = tokio::time::timeout(ANSWER_TIME, work).await;
        work.context("the database server is too slow")?.map(Some)
    }

    async fn connect(&self) -> Result<Stream> {
        let stream = tokio::time::timeout(CONNECT_TIME, self.server.connect());
        stream.await.context("the database server does not answer")?
    }

    async fn write(
        &self,
        stream: &mut Stream,
        call: Call,
        token: &ServerToken,
        check: &str,
        body: &[u8],
    ) -> Result<()> {
        let (method, path) = call.address();
        let head = Zeroizing::new(format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
             Lobster-Request-Check: {check}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n",
            self.server.host(),
            token.expose(),
            call.kind(),
            body.len()
        ));
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        Ok(stream.flush().await?)
    }

    async fn exchange(
        &self,
        mut stream: Stream,
        call: Call,
        token: &ServerToken,
        body: &[u8],
        room: Room<'_>,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        if !may_go() {
            return Ok(None);
        }
        let work = async {
            let check = hex(&random::<16>()?);
            // An early refusal comes before the server read all of a load. Then the write fails, and
            // the answer has the reason.
            let written = self.write(&mut stream, call, token, &check, body).await;
            let (head, rest) = match read_head(&mut stream, &check).await {
                Ok(read) => read,
                Err(error) => return Err(written.err().unwrap_or(error)),
            };
            let stays_open = head.stays_open && written.is_ok();
            anyhow::Ok((read_body(&mut stream, head, rest, room).await?, stays_open))
        };
        let work = tokio::time::timeout(call.time(), work).await;
        let (answer, stays_open) = work.context("the database server is too slow")??;
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        if stays_open && idle.len() < MOST_IDLE {
            idle.push((stream, Instant::now()));
        }
        Ok(Some(answer))
    }
}

/// Reads the head of an answer, and returns the bytes that came after it. It accepts only the form
/// that `lobster serve` sends, and only the answer to the request with the value `check`.
async fn read_head(stream: &mut Stream, check: &str) -> Result<(Head, Vec<u8>)> {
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
    let head = parse(head)?;
    // The HTTP library of the server answers some requests before the API sees them. After a write,
    // such an answer does not tell what was saved, so it is an error like no answer.
    if !head.is_from_api {
        bail!("the answer {} does not come from the API of the database server", head.status);
    }
    if head.check.as_deref() != Some(check) {
        bail!("the database server sent the answer to another request");
    }
    Ok((head, bytes.split_off(end + 4)))
}

async fn read_body(
    stream: &mut Stream,
    head: Head,
    mut body: Vec<u8>,
    room: Room<'_>,
) -> Result<Answer> {
    let Head { status, length, wait, .. } = head;
    let Length::Bytes(size) = length else { bail!("the answer has no length") };
    if body.len() > size {
        bail!("the answer is longer than its length");
    }
    let held = room.answer(size).await.ok_or(Busy)?;
    body.reserve_exact(size - body.len());
    let mut rest = stream.take((size - body.len()) as u64);
    while body.len() < size {
        if rest.read_buf(&mut body).await? == 0 {
            bail!("the answer is shorter than its length");
        }
    }
    Ok(Answer { status, body: body.into(), wait, held })
}

#[derive(Debug, PartialEq)]
struct Head {
    status: StatusCode,
    length: Length,
    stays_open: bool,
    wait: Option<u32>,
    is_from_api: bool,
    /// The value of the request.
    check: Option<String>,
}

/// How the body ends.
#[derive(Debug, PartialEq)]
enum Length {
    Bytes(usize),
    /// See [`super::chunks`].
    Parts,
}

fn parse(head: &str) -> Result<Head> {
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|line| line.strip_prefix("HTTP/1.1 ")?.get(..3));
    let status = StatusCode::from_bytes(status.context("the answer is not HTTP/1.1")?.as_bytes())?;
    if status.is_informational() || status.is_redirection() {
        bail!("the database server answered {status}, which it never does");
    }
    let (mut size, mut stays_open, mut wait) = (None, true, None);
    let (mut has_parts, mut is_from_api, mut check) = (false, false, None);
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
            if has_parts || !value.eq_ignore_ascii_case("chunked") {
                bail!("the answer has a wrong form");
            }
            has_parts = true;
        } else if name.eq_ignore_ascii_case("connection") {
            stays_open = !value.eq_ignore_ascii_case("close");
        } else if name.eq_ignore_ascii_case("retry-after") {
            wait = value.parse().ok();
        } else if name.eq_ignore_ascii_case("lobster-api-version") {
            is_from_api = value == "1";
        } else if name.eq_ignore_ascii_case("lobster-request-check")
            && check.replace(value.to_owned()).is_some()
        {
            bail!("the answer has two check values");
        }
    }
    // Both together are a known attack: two programs can see different ends.
    let length = match size {
        Some(_) if has_parts => bail!("the answer has two lengths"),
        Some(size) => Length::Bytes(size.context("the answer is too large")?),
        None if has_parts => Length::Parts,
        None => bail!("the answer has no length"),
    };
    Ok(Head { status, length, stays_open, wait, is_from_api, check })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// WEB-19
    #[test]
    fn only_a_plain_answer_with_one_length_is_good() {
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nX: y\r\nLobster-Api-Version: 1\r\n\
                    Lobster-Request-Check: ab";
        let good = parse(head).unwrap();
        let expected = Head {
            status: StatusCode::OK,
            length: Length::Bytes(7),
            stays_open: true,
            wait: None,
            is_from_api: true,
            check: Some("ab".into()),
        };
        assert_eq!(good, expected);
        let parts = parse("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked").unwrap();
        assert_eq!(parts.length, Length::Parts);
        let large = format!("HTTP/1.1 200 OK\r\ncontent-length: {}", MOST + 1);
        for wrong in [
            "",
            "HTTP/1.0 200 OK\r\ncontent-length: 1",
            "HTTP/1.1 200 OK",
            "HTTP/1.1 100 Continue\r\ncontent-length: 0",
            "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://x\r\ncontent-length: 0",
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\ncontent-length: 2",
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\ntransfer-encoding: chunked",
            "HTTP/1.1 200 OK\r\ntransfer-encoding: gzip, chunked",
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ntransfer-encoding: chunked",
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\nlobster-request-check: a\r\n\
             lobster-request-check: a",
            "HTTP/1.1 200 OK\r\ncontent-length: +1",
            "HTTP/1.1 200 OK\r\ncontent-length: 99999999999999999999999",
            "HTTP/1.1 é",
            &large,
        ] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }
}
