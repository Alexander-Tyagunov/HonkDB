//! The requests of a command to the server at the other end of the tunnel.
//!
//! The other computer can be a wrong one, or somebody can have changed its server. So its answers have
//! limits, and no text of it controls the terminal, see [`crate::term`].

use std::fs;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use hyper::StatusCode;
use hyper::body::Bytes;
use lobster_core::{File, write_copy};
use serde::Deserialize;
use serde_json::Value as Json;
use tokio::runtime::Runtime;
use zeroize::Zeroizing;

use super::Place;
use super::tunnel::Tunnel;
use crate::frames::store::token_text;
use crate::panel::hangup;
use crate::serve::stop_signal;
use crate::web::chunks::Chunks;
use crate::web::identity::{Server, Stream};
use crate::web::memory::Memory;
use crate::web::prompt;
use crate::web::secret::ServerToken;
use crate::web::upstream::{Answer, Call, NewFile, NoAnswer, Opened, Replaces, Upstream};
use crate::{files, target};

/// For the answers that are in the memory at one time.
const MEMORY: usize = 1 << 30;
/// A server that is still at work sends a part of an export in this time.
const PART_TIME: Duration = Duration::from_secs(45);
/// A row of the server has at most 8 MiB, and a sign of it can need two in JSON.
const MOST_LINE: usize = 20 << 20;

/// The connection and the token. The token is only in the memory.
pub struct Access {
    pub tunnel: Tunnel,
    pub server: Server,
    pub token: ServerToken,
}

impl Access {
    /// The question for the token comes after the connection, so it names a computer that `ssh` checked.
    pub fn open(place: Place) -> Result<Self> {
        let Place { host, port, token_file, server_cert } = place;
        let name = host.to_string();
        let tunnel = Tunnel::open(host, port)?;
        let server = Server::tunnel(tunnel.folder.to_path_buf(), server_cert.as_deref())?;
        let text = match token_file {
            Some(file) => token_text(&file)?,
            None => ask(&name, port, server_cert.as_deref())?,
        };
        let token = ServerToken::new(text).context("this is not a token of lobster serve")?;
        Ok(Self { tunnel, server, token })
    }
}

fn ask(host: &str, port: u16, cert: Option<&Path>) -> Result<Zeroizing<String>> {
    if cert.is_none() {
        eprintln!(
            "The token goes to the program at port {port} of {host}. SSH proves the computer, and not \
             the program."
        );
    }
    prompt::secret(&format!("Token for {host}, port {port}"), "Use --token-file FILE")
}

pub struct Client {
    access: Access,
    upstream: Upstream,
    memory: Memory,
    runtime: Runtime,
    /// A file that does not have all its data yet. A signal removes it.
    pub unfinished: Arc<Mutex<Option<PathBuf>>>,
    /// A change went out, and its answer is not here yet.
    is_waiting: Arc<AtomicBool>,
    /// The text for a change without an answer.
    unknown: String,
}

/// What an error of the server looks like.
#[derive(Deserialize)]
struct Whole {
    error: Parts,
}

#[derive(Deserialize)]
pub struct Parts {
    pub message: String,
    pub hint: Option<String>,
    pub start: Option<usize>,
    pub end: Option<usize>,
}

/// The server refused a request, for example a query with an error.
pub struct Refused {
    /// The answer as the server sent it.
    pub json: String,
    pub parts: Parts,
}

impl Refused {
    pub fn into_error(self) -> anyhow::Error {
        let hint = self.parts.hint.map(|hint| format!(" ({hint})")).unwrap_or_default();
        anyhow!("{}{hint}", self.parts.message)
    }
}

impl From<Refused> for target::Refusal {
    fn from(refused: Refused) -> Self {
        let json = refused.json.trim_end().to_owned();
        let place = refused.parts.start.zip(refused.parts.end).map(|(start, end)| start..end);
        Self { json, place, error: refused.into_error() }
    }
}

pub type Answered = std::result::Result<String, Refused>;

impl Client {
    pub fn new(access: Access) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .context("cannot start")?;
        let unfinished = Arc::new(Mutex::new(None::<PathBuf>));
        let file = Arc::clone(&unfinished);
        let is_waiting = Arc::new(AtomicBool::new(false));
        let unknown = format!(
            "nobody knows if the change is saved, because there is no complete answer. Look before you \
             try again: lobster history ssh://{}",
            access.tunnel.host()
        );
        let (waits, text) = (Arc::clone(&is_waiting), unknown.clone());
        // The question for the token took over the signals, and the runtime never gives them back. The
        // guard ends `ssh` when this process is gone.
        runtime.spawn(async move {
            tokio::select! {
                () = stop_signal() => {}
                () = hangup() => {}
            }
            // The lock stays until the end, so no new file comes after this.
            let file = file.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(path) = &*file {
                let _ = fs::remove_file(path);
            }
            if waits.load(Ordering::SeqCst) {
                eprintln!("error: {text}");
            }
            std::process::exit(1);
        });
        let upstream = Upstream::new(access.server.clone());
        let memory = Memory::new(MEMORY);
        Ok(Self { access, upstream, memory, runtime, unfinished, is_waiting, unknown })
    }

    /// Sends one request. The error is for the person; `Refused` is for the text of a query.
    pub fn ask(&mut self, call: Call, body: &[u8]) -> Result<Answered> {
        let (may_go, room) = (|| self.goes_out(call), self.memory.room(0));
        let work = self.upstream.send(call, &self.access.token, body, room, &may_go);
        let answer = self.runtime.block_on(work);
        let answer = self.came_back(answer)?;
        self.read(call, &answer)
    }

    /// Runs directly before the first byte of a request.
    fn goes_out(&self, call: Call) -> bool {
        self.is_waiting.store(call.can_save(), Ordering::SeqCst);
        true
    }

    fn came_back(&mut self, answer: Result<Option<Answer>>) -> Result<Answer> {
        self.is_waiting.store(false, Ordering::SeqCst);
        match answer {
            Ok(answer) => answer.context("the request did not go out"),
            Err(error) => {
                let is_unknown = error.is::<NoAnswer>();
                let error = self.explain(error);
                Err(if is_unknown { error.context(self.unknown.clone()) } else { error })
            }
        }
    }

    /// Reads an answer. After a change, only a clear refusal means that nothing is saved.
    fn read(&self, call: Call, answer: &Answer) -> Result<Answered> {
        let status = answer.status;
        let is_refused = status.is_client_error()
            || [StatusCode::SERVICE_UNAVAILABLE, StatusCode::INSUFFICIENT_STORAGE]
                .contains(&status);
        let result = read(answer);
        if call.can_save() && !is_refused {
            result.with_context(|| self.unknown.clone())
        } else {
            result
        }
    }

    /// Saves the body of a `/v1/write`, or only tries it when it has `dry_run`.
    pub fn save(&mut self, body: &Json) -> Result<target::Answered> {
        let is_dry = body["dry_run"] == true;
        self.save_text(Call::Write { is_dry }, body.to_string().as_bytes(), is_dry)
    }

    /// The same for a body that is a text already, and for a load.
    pub fn save_text(&mut self, call: Call, body: &[u8], is_dry: bool) -> Result<target::Answered> {
        Ok(match self.ask(call, body)? {
            Err(mut refused) if refused.parts.message.contains("unknown variant `") => {
                refused.parts.hint = Some("the server has an older version of LobsterDB".into());
                Err(refused.into())
            }
            Ok(text) => {
                let is_good = serde_json::from_str::<Json>(&text)
                    .is_ok_and(|answer| answer["committed"] == !is_dry);
                if !is_good && !is_dry {
                    bail!("the database server answered in another form: {}", self.unknown);
                }
                ensure!(is_good, "the database server answered in another form");
                Ok(text)
            }
            Err(refused) => Err(refused.into()),
        })
    }

    /// A member of `/v1/rules`, or null.
    pub fn rules(&mut self, name: &str) -> Result<Json> {
        let mut rules: Json = serde_json::from_str(&self.get(Call::Rules, b"")?)
            .context("the database server did not list the rules")?;
        Ok(rules[name].take())
    }

    /// Reads the content of a file.
    pub fn file(&mut self, place: &files::Place) -> Result<Bytes> {
        let work = self.upstream.file(place, &self.access.token, &self.memory, &|| true);
        let answer = self.runtime.block_on(work);
        let answer = self.came_back(answer)?;
        if answer.status == StatusCode::OK {
            return Ok(answer.body);
        }
        match read(&answer)? {
            Ok(_) => bail!("the database server answered in another form"),
            Err(refused) => Err(refused.into_error()),
        }
    }

    /// Writes a new file on the disk. A signal waits until all of it is there, and an error leaves no part.
    pub fn write_whole(&self, to: &Path, content: &[u8]) -> io::Result<()> {
        let _signals_wait = self.unfinished.lock().unwrap_or_else(PoisonError::into_inner);
        write_copy(to, content)
    }

    /// Saves a file in a record. It replaces the one that is there.
    pub fn save_file(&mut self, place: &files::Place, file: &File) -> Result<()> {
        let content = file.new_content().context("the file has no content")?;
        let kind = Some(file.media_type());
        let new = NewFile { name: file.name(), replaces: Replaces::Anything, kind };
        let may_go = || self.goes_out(Call::PutFile);
        let (token, memory) = (&self.access.token, &self.memory);
        let work = self.upstream.save_file((place, new), token, content, memory, &may_go);
        let answer = self.runtime.block_on(work);
        let answer = self.came_back(answer)?;
        self.read(Call::PutFile, &answer)?.map(drop).map_err(Refused::into_error)
    }

    /// The same for a request without a text of the person.
    pub fn get(&mut self, call: Call, body: &[u8]) -> Result<String> {
        self.ask(call, body)?.map_err(Refused::into_error)
    }

    /// Starts an export.
    pub fn export(&mut self, body: &[u8], most: Option<u64>) -> Result<Lines<'_>> {
        let work = self.upstream.open(&self.access.token, body, &self.memory, &|| true);
        match self.runtime.block_on(work) {
            Ok(Some(Opened::Lines(chunks))) => {
                let left = most.unwrap_or(u64::MAX);
                Ok(Lines { client: self, chunks, part: Bytes::new(), left })
            }
            Ok(Some(Opened::Refused(answer))) => match read(&answer)? {
                Ok(_) => bail!("the database server answered an export in another form"),
                Err(refused) => Err(refused.into_error()),
            },
            Ok(None) => bail!("the request did not go out"),
            Err(error) => Err(self.explain(error)),
        }
    }

    /// The web app takes no admin, because a page in a browser should not be able to do all of this.
    pub fn check_for_browser(&mut self) -> Result<()> {
        #[derive(Deserialize)]
        struct Info {
            token: Json,
        }
        let info = serde_json::from_str::<Info>(&self.get(Call::Info, b"")?);
        let token = info.context("the database server did not describe the token")?.token;
        match token["role"].as_str() {
            Some("read" | "write") => Ok(()),
            Some("admin") => bail!(
                "this token has the role admin. A browser cannot use this role: make one with read, \
                 write or a role of the database"
            ),
            _ => bail!("the database server gave the token an unknown role"),
        }
    }

    /// Ends this client, so that another runtime can use the connection.
    pub fn into_access(self) -> Access {
        self.access
    }

    fn explain(&mut self, error: anyhow::Error) -> anyhow::Error {
        // The end of `ssh` and the end of its socket do not come at one time.
        for _ in 0..4 {
            if self.access.tunnel.is_over() {
                return self.access.tunnel.lost();
            }
            thread::sleep(Duration::from_millis(50));
        }
        error.context("there is no good answer from the database server")
    }
}

fn read(answer: &Answer) -> Result<Answered> {
    let text = String::from_utf8(answer.body.to_vec());
    let text = text.context("the database server sent a text that is not UTF-8")?;
    let status = answer.status;
    if status == StatusCode::OK {
        return Ok(Ok(text));
    }
    if status == StatusCode::UNAUTHORIZED {
        bail!("the database server does not accept this token");
    }
    let whole = serde_json::from_str::<Whole>(&text);
    let parts = whole.with_context(|| format!("the database server answered {status}"))?.error;
    let refused = Refused { json: text, parts };
    // These are about the request. All others are about the server.
    if status.is_client_error()
        && ![StatusCode::MISDIRECTED_REQUEST, StatusCode::TOO_MANY_REQUESTS].contains(&status)
    {
        return Ok(Err(refused));
    }
    Err(refused.into_error())
}

/// The lines of an export, for a reader that is not `async`.
pub struct Lines<'c> {
    client: &'c mut Client,
    chunks: Chunks<Stream>,
    part: Bytes,
    /// The bytes that may still come.
    left: u64,
}

impl BufRead for Lines<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.part.is_empty() {
            let next = self.chunks.next();
            let next =
                self.client.runtime.block_on(async { tokio::time::timeout(PART_TIME, next).await });
            let next = next.map_err(|_| io::Error::other("the database server is too slow"))?;
            match next.map_err(|error| io::Error::other(self.client.explain(error)))? {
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

impl Read for Lines<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let size = self.fill_buf()?.read(out)?;
        self.consume(size);
        Ok(size)
    }
}
