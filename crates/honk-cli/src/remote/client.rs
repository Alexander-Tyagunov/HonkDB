//! The requests of a command to a server, on this computer or at the other end of the tunnel.
//!
//! The other computer can be a wrong one, or somebody can have changed its server. So its answers have
//! limits, and no text of it controls the terminal, see [`crate::term`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use honk_core::{File, write_copy};
use hyper::StatusCode;
use hyper::body::Bytes;
use rustls::pki_types::CertificateDer;
use serde::Deserialize;
use serde_json::Value as Json;
use tokio::runtime::Runtime;
use zeroize::Zeroizing;

use super::Place;
use super::address::Address;
use super::asks::Asks;
use super::lines::Lines;
use super::options::Route;
use super::reach::Reached;
use super::saved;
use super::tunnel::{Questions, Tunnel};
use crate::frames::store::token_text;
use crate::ring::file::{self, Entry, Opener};
use crate::ring::keys::{ConfirmKey, Keys, ToSign};
use crate::serve::stop_signal;
use crate::users::people::Joining;
use crate::web::identity::{self, Server, pinned};
use crate::web::memory::Memory;
use crate::web::prompt;
use crate::web::secret::ServerToken;
use crate::web::upstream::{Answer, Call, NewFile, NoAnswer, Opened, Replaces, Upstream};
use crate::web_view::hangup;
use crate::{files, target};

/// For the answers that are in the memory at one time.
const MEMORY: usize = 1 << 30;

/// Asks for a secret: the question, and another way to give it.
pub type Secret = fn(&str, &str) -> Result<Zeroizing<String>>;

/// The connection and the token. The token is only in the memory.
pub struct Access {
    /// Only for `ssh://`.
    pub tunnel: Option<Tunnel>,
    pub server: Server,
    pub token: ServerToken,
    pub address: Address,
    /// The key of a person for signatures, when the command needs it.
    pub signer: Option<ConfirmKey>,
    /// The user of the key ring. Only for the person to see.
    pub login: Option<String>,
    /// The certificate and the answers for `ssh` of a saved connection. On Windows, each connection starts `ssh`, which
    /// can ask again.
    pub found: Found,
}

#[derive(Default)]
pub struct Found {
    /// The SHA-256 of the certificate, for the next time.
    pub known: Option<String>,
    pub asks: Option<Asks>,
}

impl Access {
    /// The question for the token comes after the connection, so it names a computer that `ssh` checked.
    ///
    /// The key ring comes first. A wrong name of a user stops here, before anything goes out.
    pub fn open(place: Place) -> Result<Self> {
        Self::open_asking(place, prompt::secret)
    }

    /// The same when the standard input belongs to another process.
    pub fn open_at_terminal(place: Place) -> Result<Self> {
        Self::open_asking(place, prompt::secret_at_terminal)
    }

    fn open_asking(place: Place, secret: Secret) -> Result<Self> {
        if let Address::Saved(name) = &place.address {
            let (reached, token) = saved::open(name, secret)?;
            return Ok(Self::of(reached, token, place.address));
        }
        let Some(entry) = joined(&place)? else {
            return Self::open_with(place, Questions::Terminal, |place| ask(place, secret));
        };
        let certificate = certificate_of(&entry, &place)?;
        let (tunnel, server) = connect(&place, certificate, Questions::Terminal)?;
        let opener =
            open_ring_asking(&file::place()?, place.signs, "Or use --token-file FILE", secret)?;
        let signer = place.signs.then(|| entry.confirm_key(&opener)).transpose()?;
        let token = ServerToken::new(entry.token(&opener)?).context("a key is damaged")?;
        Ok(Self {
            tunnel,
            server,
            token,
            address: place.address,
            signer,
            login: entry.of.name,
            found: Found::default(),
        })
    }

    /// For a connection of the lists of the desktop app.
    pub fn of(reached: Reached, token: ServerToken, address: Address) -> Self {
        let Reached { tunnel, server, known, asks } = reached;
        let found = Found { known, asks };
        Self { tunnel, server, token, address, signer: None, login: None, found }
    }

    /// For the keys of a computer that joins, or that gets new ones.
    pub fn with_keys(link: (Option<Tunnel>, Server), place: Place, keys: &Keys) -> Result<Self> {
        let (tunnel, server) = link;
        let token = ServerToken::new(keys.token.clone()).context("a key is damaged")?;
        let signer = Some(keys.confirm.clone());
        Ok(Self {
            tunnel,
            server,
            token,
            address: place.address,
            signer,
            login: None,
            found: Found::default(),
        })
    }

    pub fn open_with(
        place: Place,
        questions: Questions,
        ask: impl FnOnce(&Place) -> Result<Zeroizing<String>>,
    ) -> Result<Self> {
        let certificate = place.server_cert.as_deref().map(identity::certificate).transpose()?;
        if let (Address::Here(here), None) = (&place.address, &certificate) {
            ensure!(
                !here.has_tls,
                "https:// needs --server-cert FILE, the certificate of the server, when this computer \
                 did not join it with honk login add"
            );
            // Also for a script, which can run while the server is stopped.
            eprintln!(
                "The token goes to the program at this computer, port {}. Nothing proves that it is \
                 honk serve. A socket or a certificate does.",
                place.port
            );
        }
        let (tunnel, server) = connect(&place, certificate, questions)?;
        let text = match &place.token_file {
            Some(file) => token_text(file)?,
            None => ask(&place)?,
        };
        let token = ServerToken::new(text).context("this is not a token of honk serve")?;
        Ok(Self {
            tunnel,
            server,
            token,
            address: place.address,
            signer: None,
            login: None,
            found: Found::default(),
        })
    }
}

/// The user of the key ring for a server. `None` when this computer did not join it, or with a token file.
pub fn joined(place: &Place) -> Result<Option<Entry>> {
    match place.token_file {
        None => file::find(&file::place()?, &place.id()?, place.login.as_deref()),
        Some(_) => Ok(None),
    }
}

/// The certificate in the key ring. Another one in the command is an error.
pub fn certificate_of(entry: &Entry, place: &Place) -> Result<Option<CertificateDer<'static>>> {
    let certificate = entry.of.certificate()?;
    if let Some(file) = &place.server_cert {
        ensure!(
            Some(identity::certificate(file)?) == certificate,
            "the key ring has another certificate for this server. When the server has a new one: \
             honk login certificate"
        );
    }
    Ok(certificate)
}

/// Finds the way to a server. For `ssh://`, the connection is there after this.
pub fn connect(
    place: &Place,
    certificate: Option<CertificateDer<'static>>,
    questions: Questions,
) -> Result<(Option<Tunnel>, Server)> {
    Ok(match &place.address {
        Address::Ssh(host) => {
            #[cfg(unix)]
            let (tunnel, server) = {
                let tunnel = Tunnel::open(Route::new(host.clone(), place.port), questions)?;
                let connector = certificate.map(pinned).transpose()?;
                let server = Server::tunnel(tunnel.folder.to_path_buf(), connector);
                (tunnel, server)
            };
            #[cfg(windows)]
            let (tunnel, server) = {
                let connector = certificate.map(pinned).transpose()?;
                let route = Route::new(host.clone(), place.port);
                let tunnel = Tunnel::open(route, connector, questions)?;
                let server = Server::piped(tunnel.way());
                (tunnel, server)
            };
            (Some(tunnel), server)
        }
        Address::Socket(folder) => (None, Server::socket(folder.clone())?),
        Address::Here(here) => (None, Server::here(here.port, certificate)?),
        Address::Saved(_) => bail!("this command does not work with a saved connection yet"),
    })
}

/// Asks for the password of the key ring and opens it.
pub fn open_ring(path: &Path, signs: bool, other: &str) -> Result<Opener> {
    open_ring_asking(path, signs, other, prompt::secret)
}

fn open_ring_asking(path: &Path, signs: bool, other: &str, secret: Secret) -> Result<Opener> {
    let password = secret("Password of your key ring", other)?;
    let ring = file::load(path)?.context("the key ring is gone")?;
    ring.open(path, &password, signs)
}

fn ask(place: &Place, secret: Secret) -> Result<Zeroizing<String>> {
    let Place { address, port, server_cert, .. } = place;
    let (place, proof) = match address {
        Address::Ssh(host) => {
            (format!("{host}, port {port}"), "SSH proves the computer, and not the program there.")
        }
        Address::Here(_) => (format!("this computer, port {port}"), ""),
        Address::Socket(folder) => (folder.display().to_string(), ""),
        Address::Saved(name) => (name.clone(), ""),
    };
    if server_cert.is_none() && !proof.is_empty() {
        eprintln!("The token goes to the program at {place}. {proof}");
    }
    secret(&format!("Token for {place}"), "Use --token-file FILE")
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
        let upstream = Upstream::new(access.server.clone());
        Self::with(access, upstream)
    }

    /// The server gives no more than the role `write`, also to an admin.
    pub fn for_pages(access: Access) -> Result<Self> {
        let upstream = Upstream::for_pages(access.server.clone());
        Self::with(access, upstream)
    }

    fn with(access: Access, upstream: Upstream) -> Result<Self> {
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
             try again: honk history {0}, or for a user: honk user list {0}",
            access.address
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
        let memory = Memory::new(MEMORY);
        Ok(Self { access, upstream, memory, runtime, unfinished, is_waiting, unknown })
    }

    /// Sends one request. The error is for the person; `Refused` is for the text of a query.
    pub fn ask(&mut self, call: Call, body: &[u8]) -> Result<Answered> {
        self.ask_signed(call, body, None)
    }

    fn ask_signed(&mut self, call: Call, body: &[u8], signature: Option<&str>) -> Result<Answered> {
        let answer = self.exchange(call, body, signature)?;
        self.read(call, &answer)
    }

    fn exchange(&mut self, call: Call, body: &[u8], signature: Option<&str>) -> Result<Answer> {
        let (may_go, room) = (|| self.goes_out(call), self.memory.room(0));
        // A computer that joins has no token yet.
        let token = (call != Call::Join).then_some(&self.access.token);
        let work = self.upstream.send_signed(call, (token, signature), body, room, &may_go);
        let answer = self.runtime.block_on(work);
        self.came_back(answer)
    }

    /// Sends a request with the signature of the person. Without the key for it, the server says what
    /// is missing.
    pub fn sign(&mut self, call: Call, body: &[u8]) -> Result<Answered> {
        let Some(signer) = self.access.signer.clone() else { return self.ask(call, body) };
        let to_sign: ToSign = serde_json::from_str(&self.get(Call::Sign, b"")?)
            .context("the database server gave nothing to sign")?;
        let (method, path) = call.address();
        let signature = signer.sign(&to_sign, method, path, body)?;
        self.ask_signed(call, body, Some(&signature))
    }

    /// Joins with a one-time password, and returns the answer.
    pub fn join(&mut self, joining: &Joining) -> Result<Json> {
        let body = Zeroizing::new(serde_json::to_vec(joining)?);
        let answer = self.exchange(Call::Join, &body, None)?;
        if answer.status == StatusCode::OK {
            return serde_json::from_slice(&answer.body).context("the server gave a wrong answer");
        }
        // Here, 401 is about the one-time password and not about a token.
        let whole = serde_json::from_slice::<Whole>(&answer.body);
        let parts = whole.with_context(|| format!("the server answered {}", answer.status))?.error;
        Err(Refused { json: String::new(), parts }.into_error())
    }

    /// Uses new keys from now on.
    pub fn set_keys(&mut self, keys: &Keys) -> Result<()> {
        self.access.token = ServerToken::new(keys.token.clone()).context("a key is damaged")?;
        self.access.signer = Some(keys.confirm.clone());
        Ok(())
    }

    /// Says if the server knows the token, or an error when there is no answer.
    pub fn is_known(&mut self) -> Result<bool> {
        let answer = self.exchange(Call::Info, b"", None)?;
        ensure!(
            matches!(answer.status, StatusCode::OK | StatusCode::UNAUTHORIZED),
            "the database server answered {}",
            answer.status
        );
        Ok(answer.status == StatusCode::OK)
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
                let error = explain(&mut self.access.tunnel, error);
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
        let answered = if is_dry { self.ask(call, body) } else { self.sign(call, body) };
        Ok(match answered? {
            Err(mut refused) if refused.parts.message.contains("unknown variant `") => {
                refused.parts.hint = Some("the server has an older version of HonkDB".into());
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
    pub fn export(
        &mut self,
        body: &[u8],
        most: Option<u64>,
    ) -> Result<Lines<impl FnMut(anyhow::Error) -> anyhow::Error + use<'_>>> {
        let work = self.upstream.open(&self.access.token, body, &self.memory, &|| true);
        match self.runtime.block_on(work) {
            Ok(Some(Opened::Lines(chunks))) => {
                let (runtime, tunnel) = (self.runtime.handle().clone(), &mut self.access.tunnel);
                Ok(Lines::new(runtime, chunks, most, |error| explain(tunnel, error)))
            }
            Ok(Some(Opened::Refused(answer))) => match read(&answer)? {
                Ok(_) => bail!("the database server answered an export in another form"),
                Err(refused) => Err(refused.into_error()),
            },
            Ok(None) => bail!("the request did not go out"),
            Err(error) => Err(explain(&mut self.access.tunnel, error)),
        }
    }

    /// The answer to the call `info`. `program` takes no admin, because a page in a browser or a window
    /// should not be able to do all of this.
    pub fn check_role(&mut self, program: &str) -> Result<Json> {
        let info = serde_json::from_str::<Json>(&self.get(Call::Info, b"")?);
        let info = info.context("the database server did not describe the token")?;
        match info["token"]["role"].as_str() {
            Some("read" | "write") => Ok(info),
            Some("admin") => bail!(
                "this token has the role admin. {program} cannot use this role: make one with read, \
                 write or a role of the database"
            ),
            _ => bail!("the database server gave the token an unknown role"),
        }
    }

    /// The user of the key ring.
    pub fn login(&self) -> Option<&str> {
        self.access.login.as_deref()
    }

    /// The address of the server.
    pub fn address(&self) -> &Address {
        &self.access.address
    }

    /// Ends this client, so that another runtime can use the connection.
    pub fn into_access(self) -> Access {
        self.access
    }
}

fn explain(tunnel: &mut Option<Tunnel>, error: anyhow::Error) -> anyhow::Error {
    if let Some(tunnel) = tunnel {
        // The end of `ssh` and the end of its socket do not come at one time.
        for _ in 0..4 {
            if tunnel.is_over() {
                return tunnel.lost();
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    error.context("there is no good answer from the database server")
}

fn read(answer: &Answer) -> Result<Answered> {
    let text = String::from_utf8(answer.body.to_vec());
    let text = text.context("the database server sent a text that is not UTF-8")?;
    let status = answer.status;
    if status == StatusCode::OK {
        return Ok(Ok(text));
    }
    if status == StatusCode::UNAUTHORIZED {
        bail!(
            "the database server does not accept this token or key. When an admin removed this \
             computer, or nobody used it for 30 days, join again with honk login add"
        );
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
