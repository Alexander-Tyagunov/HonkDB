//! The connection to `honk serve`. All requests with a token go through this module.
//!
//! The address comes only from the start of the program. A redirect is an error.
//!
//! Each request has a new random value, and the answer must repeat it. So one person never gets the
//! answer to a request of another one, also when a connection has one answer too many.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use honk_core::MAX_FILE;
use hyper::StatusCode;
use hyper::body::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::OwnedSemaphorePermit;
use zeroize::Zeroizing;

use super::chunks::Chunks;
use super::identity::{Server, Stream};
use super::memory::{Full, Memory, Room};
use super::secret::ServerToken;
use crate::files::{FILE_EXPECTED, FILE_NAME, Place, encode};
use crate::serve::confirm::{HEADER as SIGNATURE, MOST_ROLE};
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

/// The error for an answer that did not come in its time.
#[derive(Debug)]
pub struct Slow;

impl fmt::Display for Slow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the database server is too slow")
    }
}

/// A request that the web server can send. There are no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Describe,
    Query,
    /// Explains a pattern, and counts the values that fit.
    Pattern,
    /// With `is_dry`, the server only checks the changes.
    Write {
        is_dry: bool,
    },
    History,
    /// Finds notes of the memory.
    #[cfg(unix)]
    Recall,
    /// Reads the website content.
    #[cfg(unix)]
    Content,
    /// The limits of the server, and the rights of the token.
    Info,
    Schema,
    /// The triggers, scheduled actions and roles.
    #[cfg(unix)]
    Rules,
    /// Many records in one transaction, as lines of JSON.
    Load {
        is_dry: bool,
    },
    /// All rows of a query. Only [`Upstream::open`] can read its answer.
    Export,
    /// The live views.
    Views,
    /// With `is_dry`, the server only shows the numbers of a new view.
    ChangeViews {
        is_dry: bool,
    },
    /// The computer of a person joins with a one-time password. It has no token yet.
    #[cfg(unix)]
    Join,
    /// A value to sign.
    #[cfg(unix)]
    Sign,
    /// New keys for this computer.
    #[cfg(unix)]
    Renew,
    #[cfg(unix)]
    Users,
    #[cfg(unix)]
    ChangeUsers,
    /// The two calls of [`Upstream::file`] and [`Upstream::save_file`].
    GetFile,
    PutFile,
}

/// The parts of a request before its body.
struct Head<'h> {
    call: Call,
    /// The place of a file, when the call has one. It is not in an error or in the log.
    place: Option<&'h Place>,
    new: Option<NewFile<'h>>,
    token: Option<&'h ServerToken>,
    /// The signature of a person for this request.
    signature: Option<&'h str>,
}

/// A new file, without its content.
#[derive(Clone, Copy)]
pub struct NewFile<'f> {
    pub name: &'f str,
    pub replaces: Replaces<'f>,
    /// The media type. Without it, the server uses the ending of the name.
    pub kind: Option<&'f str>,
}

/// What the server compares in the transaction of the save.
#[derive(Clone, Copy)]
pub enum Replaces<'f> {
    /// There must be no file.
    Nothing,
    /// The SHA-256 of the file that must be there.
    Hash(&'f str),
    /// Any file, or none.
    #[cfg(unix)]
    Anything,
}

impl Call {
    pub fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Describe => ("GET", "/v1/describe"),
            Self::Query => ("POST", "/v1/query"),
            Self::Pattern => ("POST", "/v1/pattern"),
            Self::Write { .. } => ("POST", "/v1/write"),
            Self::History => ("POST", "/v1/history"),
            #[cfg(unix)]
            Self::Recall => ("POST", "/v1/recall"),
            #[cfg(unix)]
            Self::Content => ("POST", "/v1/content"),
            Self::Info => ("GET", "/v1/info"),
            Self::Schema => ("GET", "/v1/schema"),
            #[cfg(unix)]
            Self::Rules => ("GET", "/v1/rules"),
            Self::Load { .. } => ("POST", "/v1/load"),
            Self::Export => ("POST", "/v1/export"),
            Self::Views => ("GET", "/v1/views"),
            Self::ChangeViews { .. } => ("POST", "/v1/views"),
            #[cfg(unix)]
            Self::Join => ("POST", "/v1/join"),
            #[cfg(unix)]
            Self::Sign => ("POST", "/v1/sign"),
            #[cfg(unix)]
            Self::Renew => ("POST", "/v1/renew"),
            #[cfg(unix)]
            Self::Users => ("GET", "/v1/users"),
            #[cfg(unix)]
            Self::ChangeUsers => ("POST", "/v1/users"),
            // The place comes after these.
            Self::GetFile => ("GET", "/v1/file"),
            Self::PutFile => ("PUT", "/v1/file"),
        }
    }

    /// Nobody may send it two times on its own.
    pub fn is_write(self) -> bool {
        #[cfg(unix)]
        if matches!(self, Self::Renew | Self::ChangeUsers) {
            return true;
        }
        matches!(
            self,
            Self::Write { .. }
                | Self::Load { .. }
                | Self::PutFile
                | Self::ChangeViews { is_dry: false }
        )
    }

    /// The server can have saved something when its answer does not arrive.
    pub fn can_save(self) -> bool {
        #[cfg(unix)]
        if self == Self::Renew {
            // The key ring knows how to find out.
            return false;
        }
        self.is_write()
            && !matches!(self, Self::Write { is_dry: true } | Self::Load { is_dry: true })
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Load { .. } => "application/x-ndjson",
            // The server then uses the ending of the name, and nobody has to believe a browser.
            Self::PutFile => "application/octet-stream",
            _ => "application/json",
        }
    }

    /// The most bytes of an answer.
    fn most(self) -> usize {
        if self == Self::GetFile { MAX_FILE } else { MOST }
    }

    fn time(self) -> Duration {
        if matches!(self, Self::Load { .. }) { LOAD_TIME } else { ANSWER_TIME }
    }
}

/// The error of a change that went out without a complete answer. Nobody knows if the server saved it.
#[derive(Debug)]
pub struct NoAnswer;

impl fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the answer to a change did not arrive")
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

/// The answer to an export.
pub enum Opened {
    Lines(Chunks<Stream>),
    /// The server refused it.
    Refused(Answer),
}

pub struct Upstream {
    server: Server,
    /// The server gives no more than the role `write`, also to an admin.
    is_for_pages: bool,
    idle: Mutex<Vec<(Stream, Instant)>>,
}

impl Upstream {
    pub fn new(server: Server) -> Self {
        Self { server, is_for_pages: false, idle: Mutex::default() }
    }

    /// For the pages in a browser. A script in such a page must not back up or purge, whoever signed in.
    pub fn for_pages(server: Server) -> Self {
        Self { is_for_pages: true, ..Self::new(server) }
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
        let head = Head { call, place: None, new: None, token: Some(token), signature: None };
        self.send_with(&head, body, room, may_go).await
    }

    /// The same with the signature of a person, or without a token for [`Call::Join`].
    #[cfg(unix)]
    pub async fn send_signed(
        &self,
        call: Call,
        (token, signature): (Option<&ServerToken>, Option<&str>),
        body: &[u8],
        room: Room<'_>,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        let head = Head { call, place: None, new: None, token, signature };
        self.send_with(&head, body, room, may_go).await
    }

    /// Reads the file of a record. The server has no way to read only its first bytes.
    pub async fn file(
        &self,
        place: &Place,
        token: &ServerToken,
        memory: &Memory,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        let (place, token) = (Some(place), Some(token));
        let head = Head { call: Call::GetFile, place, new: None, token, signature: None };
        self.send_with(&head, b"", memory.room(0), may_go).await
    }

    /// Saves a file in a record that exists.
    pub async fn save_file(
        &self,
        (place, new): (&Place, NewFile<'_>),
        token: &ServerToken,
        content: &[u8],
        memory: &Memory,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        let (place, new, token) = (Some(place), Some(new), Some(token));
        let head = Head { call: Call::PutFile, place, new, token, signature: None };
        self.send_with(&head, content, memory.room(0), may_go).await
    }

    async fn send_with(
        &self,
        head: &Head<'_>,
        body: &[u8],
        room: Room<'_>,
        may_go: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Answer>> {
        // The server can close an old connection at each moment. Then nobody knows if it did a
        // write, so a write gets a new connection and is never sent two times.
        let old = if head.call.is_write() { None } else { self.idle() };
        if let Some(stream) = old {
            let result = self.exchange(stream, head, body, room, may_go).await;
            // The server did its work, so the same request again would only wait a second time.
            if result.as_ref().err().is_none_or(anyhow::Error::is::<Full>) {
                return result;
            }
        }
        // Without a connection, nothing went out, so this error is not a missing answer.
        let stream = self.connect().await?;
        let answer = self.exchange(stream, head, body, room, may_go).await;
        if head.call.can_save() { answer.context(NoAnswer) } else { answer }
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
            let (call, token) = (Call::Export, Some(token));
            let head = Head { call, place: None, new: None, token, signature: None };
            self.write(&mut stream, &head, &check, body).await?;
            let (head, rest) = read_head(&mut stream, &check, MOST).await?;
            match head.length {
                Length::Parts if head.status == StatusCode::OK => {
                    Ok(Opened::Lines(Chunks::new(stream, rest)))
                }
                _ => read_body(&mut stream, head, rest, memory.room(0)).await.map(Opened::Refused),
            }
        };
        let work = tokio::time::timeout(ANSWER_TIME, work).await;
        work.context(Slow)?.map(Some)
    }

    async fn connect(&self) -> Result<Stream> {
        let stream = tokio::time::timeout(CONNECT_TIME, self.server.connect());
        stream.await.context("the database server does not answer")?
    }

    async fn write(
        &self,
        stream: &mut Stream,
        head: &Head<'_>,
        check: &str,
        body: &[u8],
    ) -> Result<()> {
        let (method, path) = head.call.address();
        // The place and the name are encoded, the hash has only hex digits, and `File` checked the
        // media type, so no text of a person can end the line.
        let mut path = head.place.map_or_else(|| path.to_owned(), Place::address);
        let mut more = String::new();
        let mut kind = head.call.kind();
        if let Some(new) = head.new {
            more = format!("{FILE_NAME}: {}\r\n", encode(new.name));
            match new.replaces {
                Replaces::Hash(hash) => {
                    path += "&expected=sha256";
                    more += &format!("{FILE_EXPECTED}: {hash}\r\n");
                }
                Replaces::Nothing => path += "&expected=null",
                #[cfg(unix)]
                Replaces::Anything => {}
            }
            kind = new.kind.unwrap_or(kind);
        }
        if self.is_for_pages {
            more += &format!("{MOST_ROLE}: write\r\n");
        }
        if let Some(signature) = head.signature {
            more += &format!("{SIGNATURE}: {signature}\r\n");
        }
        let token = head
            .token
            .map(|token| Zeroizing::new(format!("Authorization: Bearer {}\r\n", token.expose())));
        let head = Zeroizing::new(format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n{}\
             Honk-Request-Check: {check}\r\nContent-Type: {}\r\n{}Content-Length: {}\r\n\r\n",
            self.server.host(),
            token.as_deref().map_or("", String::as_str),
            kind,
            more,
            body.len()
        ));
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        Ok(stream.flush().await?)
    }

    async fn exchange(
        &self,
        mut stream: Stream,
        request: &Head<'_>,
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
            let written = self.write(&mut stream, request, &check, body).await;
            let most = request.call.most();
            let (head, rest) = match read_head(&mut stream, &check, most).await {
                Ok(read) => read,
                Err(error) => return Err(written.err().unwrap_or(error)),
            };
            let stays_open = head.stays_open && written.is_ok();
            anyhow::Ok((read_body(&mut stream, head, rest, room).await?, stays_open))
        };
        let work = tokio::time::timeout(request.call.time(), work).await;
        let (answer, stays_open) = work.context(Slow)??;
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        if stays_open && idle.len() < MOST_IDLE {
            idle.push((stream, Instant::now()));
        }
        Ok(Some(answer))
    }
}

/// Reads the head of an answer, and returns the bytes that came after it. It accepts only the form
/// that `honk serve` sends, and only the answer to the request with the value `check`.
async fn read_head(stream: &mut Stream, check: &str, most: usize) -> Result<(AnswerHead, Vec<u8>)> {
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
    let head = parse(head, most)?;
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
    head: AnswerHead,
    mut body: Vec<u8>,
    room: Room<'_>,
) -> Result<Answer> {
    let AnswerHead { status, length, wait, .. } = head;
    let Length::Bytes(size) = length else { bail!("the answer has no length") };
    if body.len() > size {
        bail!("the answer is longer than its length");
    }
    let held = room.answer(size).await.context(Full)?;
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
struct AnswerHead {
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

fn parse(head: &str, most: usize) -> Result<AnswerHead> {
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
            size = Some(value.parse().ok().filter(|size| *size <= most));
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if has_parts || !value.eq_ignore_ascii_case("chunked") {
                bail!("the answer has a wrong form");
            }
            has_parts = true;
        } else if name.eq_ignore_ascii_case("connection") {
            stays_open = !value.eq_ignore_ascii_case("close");
        } else if name.eq_ignore_ascii_case("retry-after") {
            wait = value.parse().ok();
        } else if name.eq_ignore_ascii_case("honk-api-version") {
            is_from_api = value == "1";
        } else if name.eq_ignore_ascii_case("honk-request-check")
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
    Ok(AnswerHead { status, length, stays_open, wait, is_from_api, check })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// WEB-19
    #[test]
    fn only_a_plain_answer_with_one_length_is_good() {
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nX: y\r\nHonk-Api-Version: 1\r\n\
                    Honk-Request-Check: ab";
        let good = parse(head, MOST).unwrap();
        let expected = AnswerHead {
            status: StatusCode::OK,
            length: Length::Bytes(7),
            stays_open: true,
            wait: None,
            is_from_api: true,
            check: Some("ab".into()),
        };
        assert_eq!(good, expected);
        let parts = parse("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked", MOST).unwrap();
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
            "HTTP/1.1 200 OK\r\ncontent-length: 1\r\nhonk-request-check: a\r\n\
             honk-request-check: a",
            "HTTP/1.1 200 OK\r\ncontent-length: +1",
            "HTTP/1.1 200 OK\r\ncontent-length: 99999999999999999999999",
            "HTTP/1.1 é",
            &large,
        ] {
            assert!(parse(wrong, MOST).is_err(), "{wrong}");
        }
    }
}
