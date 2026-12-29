//! `honk app-link`: the connection of the desktop app to a database on another computer.
//!
//! The app has no code for a network. It starts this program and talks to it only through the standard
//! input and output, so no port and no file is open to others. Both sides send frames: one line of JSON,
//! and then the number of bytes that its member `bytes` gives.
//!
//! 1. This program says its version at once. Only an app with the same version goes on.
//! 2. The app sends `{"token":"…","secret":"…"}`. `secret` is the password or the passphrase for `ssh` as hexadecimal
//!    digits, see [`super::asks`]. With `--login`, the token comes from [`crate::ring::for_app`], and the entry of the
//!    key ring has the certificate. The server gives an admin no more than the role `write`.
//! 3. When only the person can decide or give something, it ends with `{"ended":…,"unknown":…}`, see
//!    [`super::reach::Unknown`]. The app then starts it again with the answer.
//! 4. It says `{"ready":…,"known":…}` with the answer to the call `info`, and with the SHA-256 of the certificate for
//!    the next time. Then the app sends requests such as
//!    `{"n":1,"call":"query","bytes":20}`, and each one gets an answer with its number. Up to
//!    [`AT_ONE_TIME`] requests can be on their way.
//! 5. It ends when its input ends, also when the app is gone after `kill -9`. When the connection ends,
//!    it says `{"ended":"…"}` first. It never connects again, and never sends a request a second time.
//!
//! With `--add-user`, the token in step 2 is empty, and before step 4 comes `{"token":"…"}`, see [`super::access`]. The
//! rest uses this token. `{"done":"server"}` says that the way to the server is there.
//!
//! The app can only select one of the calls in [`Task`], with `write` only change records, and with
//! `change_views` only change live views. The address, the header and the token are not its choice. A
//! frame of another form ends the connection.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use anyhow::{Context, Result, bail, ensure};
use honk_connections::steps::Step;
use honk_core::Zone;
use honk_import::{FileKind, Step as FileStep};
use honk_views::files::private;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{Receiver, channel};
use tokio::task::AbortHandle;
use zeroize::Zeroizing;

use super::access;
use super::address::{Address, Here};
use super::client::{self, Access, Client, Found};
use super::host::{Host, starts_with};
use super::lines::Lines;
use super::options::LOCAL;
use super::reach::{Reached, To, Unknown, reach};
use super::tunnel::{Questions, Tunnel};
use super::{PORT, RemoteArgs};
use crate::console;
use crate::files::Place;
use crate::names;
use crate::token::unhex;
use crate::values;
use crate::web::files::write_table;
use crate::web::memory::Memory;
use crate::web::secret::ServerToken;
use crate::web::upstream::{Answer, Call, NoAnswer, Opened, Upstream};

const DIRECT: &str = "tcp://";
/// The requests that can wait for an answer at one time.
const AT_ONE_TIME: usize = 8;
/// The most bytes of a line and of a body from the app.
const MOST_LINE: u64 = 64 << 10;
/// The most bytes of the line with the token.
const MOST_FIRST_LINE: usize = 4 << 10;
const MOST_BODY: usize = 64 << 20;
/// For the answers that are in the memory at one time.
const MEMORY: usize = 1 << 30;
/// With steps, all rows of an export are in the memory.
const MOST_WITH_STEPS: u64 = 1 << 30;
/// The app learns about an export after each part with this number of rows.
const ROWS_TOLD: u64 = 5000;

#[derive(clap::Args)]
pub struct Args {
    /// `ssh://HOST`, a server on this computer from the key ring, or `tcp://NAME` for a direct connection
    host: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The name of the server, as the computer of `ssh` sees it
    #[arg(long, default_value = LOCAL)]
    to: String,
    /// The private key for `ssh`
    #[arg(long)]
    ssh_key: Option<PathBuf>,
    /// The program that reaches the computer of `ssh`, as `ProxyCommand`. Only the person writes it.
    #[arg(long)]
    ssh_proxy: Option<String>,
    /// The name under which ssh remembers the key of its computer
    #[arg(long, value_name = "NAME")]
    ssh_alias: Option<String>,
    /// `ssh` reads its settings files too, and `ssh://HOST` can be a name from there
    #[arg(long)]
    ssh_settings: bool,
    /// The SHA-256 of the certificate from before
    #[arg(long)]
    known: Option<String>,
    /// The fingerprint of the key of a new computer that the person accepted
    #[arg(long)]
    trust: Option<String>,
    /// The proxy proves the computer of `ssh`, so nobody has to look at its first key
    #[arg(long, requires = "ssh_proxy")]
    takes_new_computer: bool,
    /// Adds a user with this name to the database on the computer of `ssh`, says its token, and uses it
    #[arg(long, conflicts_with = "login")]
    add_user: Option<String>,
}

impl Args {
    fn is_direct(&self) -> bool {
        starts_with(&self.host, DIRECT)
    }

    fn to(&self, place: Option<&super::Place>) -> Result<To> {
        let (ssh, host) = match place.map(|place| &place.address) {
            Some(Address::Ssh(host)) => (Some(host.clone()), self.to.clone()),
            Some(_) => bail!("this server needs --login"),
            None => (
                None,
                self.host
                    .to_str()
                    .and_then(|text| text.get(DIRECT.len()..))
                    .context("the address has a character that is not possible in it")?
                    .to_owned(),
            ),
        };
        Ok(To {
            ssh,
            host: name(&host)?,
            port: self.remote.server_port.unwrap_or(PORT),
            key: self.ssh_key.clone(),
            proxy: self.ssh_proxy.clone(),
            alias: self.ssh_alias.clone(),
            settings: self.ssh_settings,
            cert: self.remote.server_cert.clone(),
            known: self.known.clone(),
            trusted: self.trust.clone(),
            takes_new: self.takes_new_computer,
        })
    }
}

/// The name or the address of a computer, without a user and a port, and IPv6 without brackets.
pub fn name(text: &str) -> Result<String> {
    let is_v6 = text.parse::<std::net::Ipv6Addr>().is_ok();
    let text = if is_v6 { format!("ssh://[{text}]") } else { format!("ssh://{text}") };
    match Host::read(Path::new(&text))? {
        Some(Host { user: None, name, port: None }) => Ok(name),
        _ => bail!("write only the name of the computer of the database"),
    }
}

/// The line before a body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    n: u64,
    call: Task,
    #[serde(default)]
    bytes: usize,
}

/// All that the app can ask for.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Task {
    Schema,
    Query,
    History,
    /// Changes records, see [`check_write`].
    Write,
    /// The live views of the server.
    Views,
    /// Shows a preview of a live view, or publishes, stops or removes one. The server checks the right.
    ChangeViews,
    /// The content of a file in a record.
    File {
        collection: String,
        #[serde(with = "values::id")]
        id: u64,
        field: String,
    },
    /// Writes the rows of a query to a new file on this computer.
    Export {
        path: PathBuf,
        kind: String,
        /// The name of the sheet in Excel.
        name: String,
        steps: Vec<String>,
        zone: String,
    },
    /// The app does not need the answer to this request any more.
    Stop,
}

struct Request {
    n: u64,
    task: Task,
    body: Vec<u8>,
}

/// One frame for the app.
struct Frame {
    head: Json,
    /// The answer has its place in the memory until it is written.
    answer: Option<Answer>,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    if !console::has_program() {
        bail!("this command is only for the desktop app. Use honk shell ssh://HOST");
    }
    let (frames, out) = mpsc::channel();
    let writer = thread::spawn(move || write(&out));
    let result = connect(args, &frames);
    let is_good = result.is_ok();
    if let Err(error) = result {
        let mut head = json!({ "ended": format!("{error:#}") });
        if let Some(unknown) = error.downcast_ref::<Unknown>() {
            head["unknown"] = json!(unknown);
        }
        let _ = frames.send(Frame { head, answer: None });
    }
    drop(frames);
    let _ = writer.join();
    Ok(if is_good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// Waits for the end of `ssh`. `None` when there is none.
async fn end(tunnel: Option<&mut Tunnel>) -> Option<anyhow::Error> {
    let tunnel = tunnel?;
    tunnel.end().await;
    Some(tunnel.lost())
}

fn connect(args: &Args, frames: &mpsc::Sender<Frame>) -> Result<()> {
    let say = |head: Json| {
        frames.send(Frame { head, answer: None }).context("the app does not listen any more")
    };
    say(json!({ "version": env!("CARGO_PKG_VERSION") }))?;
    let place = if args.is_direct() { None } else { args.remote.place(&args.host)? };
    ensure!(place.is_some() || args.is_direct(), "this is not an address of a server");
    // Without --login, the person gives a token, also when the key ring has this server.
    let joined = place.as_ref().filter(|place| place.login.is_some());
    let entry = joined.map(client::joined).transpose()?.flatten();
    let to = if entry.is_none() { Some(args.to(place.as_ref())?) } else { None };
    let (secrets, first) = mpsc::channel();
    let (requests, tasks) = channel(AT_ONE_TIME);
    // From the start, because the app can go away while `ssh` still connects.
    // Not `io::stdin()` itself, because its buffer would keep the token.
    let mut input = console::input()?;
    thread::spawn(move || {
        let result = (|| {
            let _ = secrets.send(read_secrets(&mut input)?);
            let mut input = BufReader::new(input);
            while let Some(request) = read(&mut input)? {
                // `serve` takes each one at once, so a full list comes from an app that does not wait.
                requests.try_send(request)?;
            }
            anyhow::Ok(())
        })();
        // The guard sees the end of this process. It ends `ssh` and removes the folder.
        std::process::exit(i32::from(result.is_err()));
    });
    let Secrets { token, secret } = first.recv().context("the app sent no token")?;
    let to_token = |text| ServerToken::new(text).context("this is not a token of honk serve");
    let given = if args.add_user.is_none() { Some(to_token(token)?) } else { None };
    let mut made = None;
    let is_there = || say(json!({ "done": Step::Server }));
    // On Windows, a later connection can have a question too.
    let (tunnel, server, known, _asks) = match (entry, &place, &to) {
        (Some(entry), Some(place), _) => {
            let certificate = client::certificate_of(&entry, place)?;
            let (tunnel, server) = client::connect(place, certificate, Questions::Never)?;
            (tunnel, server, None, None)
        }
        (_, _, Some(to)) => {
            let Reached { tunnel, server, known, asks } = match &args.add_user {
                None => reach(to, secret).inspect(|_| drop(is_there()))?,
                Some(name) => access::reach_with_user(to, &secret, name, &is_there, |new| {
                    say(json!({ "token": *new }))?;
                    made = Some(to_token(new)?);
                    Ok(())
                })?,
            };
            (tunnel, server, known, asks)
        }
        _ => bail!("this is not an address of a server"),
    };
    let token = given.or(made).context("there is no token")?;
    // Only the texts for a command use the address.
    let address = place.map_or(Address::Here(Here { port: PORT, has_tls: true }), |p| p.address);
    let mut client = Client::for_pages(Access {
        tunnel,
        server,
        token,
        address,
        signer: None,
        login: None,
        found: Found::default(),
    })?;
    let info = client.check_role("The desktop app")?;
    let Access { mut tunnel, server, token, .. } = client.into_access();
    say(json!({ "ready": info, "known": known }))?;
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let link = Arc::new(Link {
        upstream: Upstream::for_pages(server),
        token,
        memory: Memory::new(MEMORY),
        frames: frames.clone(),
    });
    let result = runtime.block_on(async {
        tokio::select! {
            result = serve(link, tasks) => result,
            // A server on this computer has no `ssh` that can end.
            Some(error) = end(tunnel.as_mut()) => Err(error),
        }
    });
    // The requests that wait for an answer do not get one.
    runtime.shutdown_background();
    result
}

/// The first line of the app. The error does not have the text, and no other copy of it stays in the memory.
/// `input` must have no buffer.
fn read_secrets(input: &mut impl Read) -> Result<Secrets> {
    /// It points into the line, so a token with an escape is wrong.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Line<'l> {
        token: &'l str,
        #[serde(default)]
        secret: &'l str,
    }
    let line = line(input, MOST_FIRST_LINE)?;
    let line = serde_json::from_slice::<Line>(&line);
    let line = line.ok().context("this is not a token")?;
    let secret = unhex(line.secret).map(Zeroizing::new);
    let secret = secret.as_deref().and_then(|secret| std::str::from_utf8(secret).ok());
    let secret = secret.context("this is not a password")?;
    Ok(Secrets { token: Zeroizing::new(line.token.to_owned()), secret: secret.to_owned().into() })
}

/// What the person gave.
struct Secrets {
    token: Zeroizing<String>,
    /// For `ssh`. It can be empty.
    secret: Zeroizing<String>,
}

/// One line with a secret. It has its full size from the start, because one that grows leaves copies.
pub fn line(input: &mut impl Read, most: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut line = Zeroizing::new(vec![0; most]);
    let mut size = 0;
    while !line[..size].ends_with(b"\n") {
        let next = line.get_mut(size..=size).context("the line is too long")?;
        input.read_exact(next)?;
        size += 1;
    }
    line.truncate(size);
    Ok(line)
}

/// The next request, or `None` at the end.
fn read(input: &mut impl BufRead) -> Result<Option<Request>> {
    let mut line = String::new();
    if input.by_ref().take(MOST_LINE).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let Head { n, call: task, bytes } = serde_json::from_str(&line)?;
    if bytes > MOST_BODY {
        bail!("a request is too large");
    }
    let mut body = vec![0; bytes];
    input.read_exact(&mut body)?;
    Ok(Some(Request { n, task, body }))
}

fn write(frames: &mpsc::Receiver<Frame>) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for Frame { mut head, answer } in frames {
        let body = answer.as_ref().map_or(&[][..], |answer| &answer.body);
        head["bytes"] = body.len().into();
        writeln!(out, "{head}")?;
        out.write_all(body)?;
        out.flush()?;
    }
    Ok(())
}

struct Link {
    upstream: Upstream,
    token: ServerToken,
    memory: Memory,
    frames: mpsc::Sender<Frame>,
}

/// Runs until the process ends, because the thread that reads the input ends it.
async fn serve(link: Arc<Link>, mut requests: Receiver<Request>) -> Result<()> {
    let running = Arc::new(Mutex::new(HashMap::<u64, AbortHandle>::new()));
    while let Some(Request { n, task, body }) = requests.recv().await {
        let mut all = running.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(task, Task::Stop) {
            if let Some(handle) = all.remove(&n) {
                handle.abort();
            }
            continue;
        }
        if all.len() == AT_ONE_TIME || all.contains_key(&n) {
            bail!("the app sent too many requests at one time");
        }
        let (link, own) = (Arc::clone(&link), Arc::clone(&running));
        // The lock is still held, so the entry is there before the work can remove it.
        let work = tokio::spawn(async move {
            let frame = link.answer(n, task, body).await;
            own.lock().unwrap_or_else(PoisonError::into_inner).remove(&n);
            let _ = link.frames.send(frame);
        });
        all.insert(n, work.abort_handle());
    }
    Ok(())
}

/// What a request gave.
enum Done {
    Answer(Answer),
    /// A new file has this number of rows.
    Rows(usize),
}

impl Link {
    async fn answer(&self, n: u64, task: Task, body: Vec<u8>) -> Frame {
        match self.run(n, task, body).await {
            Ok(Done::Answer(answer)) => {
                let head = json!({ "n": n, "status": answer.status.as_u16() });
                Frame { head, answer: Some(answer) }
            }
            Ok(Done::Rows(rows)) => {
                Frame { head: json!({ "n": n, "status": 200, "rows": rows }), answer: None }
            }
            Err(error) => {
                // After this, nobody knows if the server saved a change.
                let is_unknown = error.is::<NoAnswer>();
                let head =
                    json!({ "n": n, "error": format!("{error:#}"), "is_unknown": is_unknown });
                Frame { head, answer: None }
            }
        }
    }

    async fn run(&self, n: u64, task: Task, body: Vec<u8>) -> Result<Done> {
        let call = match task {
            Task::Schema => Call::Schema,
            Task::Query => Call::Query,
            Task::History => Call::History,
            Task::Write => {
                check_write(&body)?;
                Call::Write { is_dry: false }
            }
            Task::Views => Call::Views,
            Task::ChangeViews => {
                // As in a write, a name must be there only one time.
                names::check(&body)?;
                let change: Json = serde_json::from_slice(&body)?;
                Call::ChangeViews { is_dry: change["act"] == "preview" }
            }
            Task::File { collection, id, field } => {
                let place = Place { collection, id, field };
                let work = self.upstream.file(&place, &self.token, &self.memory, &|| true);
                return work.await?.context("the request did not go out").map(Done::Answer);
            }
            Task::Export { path, kind, name, steps, zone } => {
                let kind: FileKind = kind.parse()?;
                let steps = steps.iter().map(|step| FileStep::read(step));
                let steps = steps.collect::<Result<Vec<_>, _>>()?;
                let zone = Zone::find(&zone)?;
                let work = self.upstream.open(&self.token, &body, &self.memory, &|| true);
                let chunks = match work.await?.context("the request did not go out")? {
                    Opened::Lines(chunks) => chunks,
                    Opened::Refused(answer) => return Ok(Done::Answer(answer)),
                };
                let most = (!steps.is_empty()).then_some(MOST_WITH_STEPS);
                let lines = Lines::new(Handle::current(), chunks, most, |error| error);
                let is_stopped = Arc::<AtomicBool>::default();
                let _stop = Stop(Arc::clone(&is_stopped));
                let lines = Counted { lines, n, rows: 0, is_stopped, frames: self.frames.clone() };
                let work = move || write_file(lines, &path, kind, &name, &steps, zone);
                return Ok(Done::Rows(tokio::task::spawn_blocking(work).await??));
            }
            Task::Stop => bail!("there is nothing to stop"),
        };
        let work = self.upstream.send(call, &self.token, &body, self.memory.room(0), &|| true);
        work.await?.context("the request did not go out").map(Done::Answer)
    }
}

/// Permits only changes of records, and none that could replace what another person saved. The server
/// checks the rest.
fn check_write(body: &[u8]) -> Result<()> {
    // A name that is there two times could mean one thing here and another one at the server.
    names::check(body)?;
    let whole: Json = serde_json::from_slice(body)?;
    let changes = whole["changes"].as_array().context("a write needs changes")?;
    let is_allowed = |change: &Json| match change["op"].as_str() {
        Some("insert") => true,
        Some("update" | "delete") => change["expected"].is_object(),
        _ => false,
    };
    if !changes.iter().all(is_allowed) {
        bail!("the desktop app can only add, change and delete records of this database");
    }
    Ok(())
}

/// The app gives the name of a new file. An incomplete one goes away.
fn write_file(
    lines: impl BufRead,
    path: &Path,
    kind: FileKind,
    name: &str,
    steps: &[FileStep],
    zone: Zone,
) -> Result<usize> {
    let file = private().create_new(true).open(path);
    let file = file.with_context(|| format!("cannot make {}", path.display()))?;
    let result = write_table(lines, BufWriter::new(file), kind, name, steps, zone);
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    Ok(result?)
}

/// Tells the app how many rows are done, and ends when the app does not want the file any more.
struct Counted<L> {
    lines: L,
    n: u64,
    rows: u64,
    is_stopped: Arc<AtomicBool>,
    frames: mpsc::Sender<Frame>,
}

impl<L: Read> Read for Counted<L> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.lines.read(out)
    }
}

impl<L: BufRead> BufRead for Counted<L> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.lines.fill_buf()
    }

    fn consume(&mut self, count: usize) {
        self.lines.consume(count);
    }

    fn read_line(&mut self, text: &mut String) -> io::Result<usize> {
        // It is one independent value, so the order of other memory does not matter.
        if self.is_stopped.load(Ordering::Relaxed) {
            return Err(io::Error::other("the export was stopped"));
        }
        let size = self.lines.read_line(text)?;
        self.rows += 1;
        if self.rows.is_multiple_of(ROWS_TOLD) {
            let head = json!({ "n": self.n, "rows": self.rows });
            let _ = self.frames.send(Frame { head, answer: None });
        }
        Ok(size)
    }
}

/// Ends the thread of an export together with its task.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn the_app_can_only_select_a_call() {
        let good = b"{\"n\":7,\"call\":\"query\",\"bytes\":3}\nabc{\"n\":8,\"call\":\"stop\"}\n";
        let mut input = &good[..];
        let first = read(&mut input).unwrap().unwrap();
        assert!(matches!((first.n, &first.task, &first.body[..]), (7, Task::Query, b"abc")));
        assert!(matches!(read(&mut input).unwrap().unwrap().task, Task::Stop));
        assert!(read(&mut input).unwrap().is_none());
        let large = format!("{{\"n\":1,\"call\":\"query\",\"bytes\":{}}}\n", MOST_BODY + 1);
        let long = format!("{{\"n\":1,\"call\":\"{}\"}}\n", "a".repeat(MOST_LINE as usize));
        for wrong in [
            "\n",
            "{}\n",
            "{\"n\":1,\"call\":\"backup\"}\n",
            "{\"n\":1,\"call\":{\"change_views\":{\"path\":\"/v1/write\"}}}\n",
            "{\"n\":1,\"call\":\"query\",\"path\":\"/v1/backup\"}\n",
            "{\"n\":1,\"call\":{\"file\":{\"collection\":\"a\",\"id\":\"1\",\"field\":\"b\",\"x\":1}}}\n",
            "{\"n\":1,\"call\":\"GET /metrics\"}\n",
            "{\"n\":1,\"call\":\"query\",\"bytes\":9}\nabc",
            &large,
            &long,
        ] {
            assert!(read(&mut wrong.as_bytes()).is_err(), "{}", &wrong[..wrong.len().min(60)]);
        }
    }

    #[test]
    fn a_write_changes_only_records_that_the_person_saw() {
        let is_good =
            |changes: &str| check_write(format!("{{\"changes\":[{changes}]}}").as_bytes()).is_ok();
        let insert = r#"{"op":"insert","collection":"a","record":{}}"#;
        let delete = r#"{"op":"delete","collection":"a","id":"1","expected":{"b":null}}"#;
        assert!(is_good(&format!("{insert},{delete}")));
        for wrong in [
            r#"{"op":"purge","collection":"a","id":"1"}"#,
            r#"{"op":"run","action":"delete a"}"#,
            r#"{"op":"undo","change":1}"#,
            r#"{"op":"create_index","collection":"a","field":"b"}"#,
            r#"{"op":"delete","collection":"a","id":"1"}"#,
            r#"{"op":"update","collection":"a","id":"1","record":{},"expected":null}"#,
            r#"{"op":"insert","op":"purge","collection":"a","id":"1"}"#,
            "1",
        ] {
            assert!(!is_good(&format!("{insert},{wrong}")), "{wrong}");
        }
        assert!(check_write(b"{}").is_err());
    }

    #[test]
    fn an_error_about_the_token_does_not_show_it() {
        let long = format!("{{\"token\":\"marker{}\"}}\n", "a".repeat(MOST_FIRST_LINE));
        for wrong in [
            "",
            "marker\n",
            "{\"token\":\"marker\",\"x\":1}\n",
            "{\"token\":[\"marker\"]}\n",
            &long,
        ] {
            let error = read_secrets(&mut wrong.as_bytes()).err().unwrap();
            assert!(!format!("{error:?}").contains("marker"));
        }
        // The next request stays where it is.
        let mut input = &b"{\"token\":\"a_b\",\"secret\":\"6122\"}\n{}"[..];
        let secrets = read_secrets(&mut input).unwrap();
        assert_eq!((secrets.token.as_str(), secrets.secret.as_str()), ("a_b", "a\""));
        assert_eq!(input, b"{}");
    }
}
