//! The way to the computer of the server on Windows: each connection is a `ssh -W` of its own.
//!
//! `ssh` of Windows cannot give this computer a private socket. A port would be open to all programs
//! here, and another one could take it before `ssh` does. So `ssh` has no port and no socket here: it
//! connects its standard input and output with the port of `honk serve` on the other computer, and only
//! this process has the other ends.
//!
//! 1. A connection counts only when the server answered through it: with the handshake of TLS, or with
//!    the answer to a request without a token. An error before that means that nothing went out.
//! 2. The `ssh` of a connection ends with it. When this program ends by force, the system closes the
//!    input and the output of `ssh`. An idle `ssh` then ends at once. While the server sends, or does
//!    not answer, `ssh` can stay until the server closes the connection. No program can use this `ssh`.
//! 3. When a connection that stood breaks, the way is over, and [`Way::end`] returns. A person connects
//!    again.

#[cfg(windows)]
use std::env;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, copy, duplex, split};
use tokio::process::{Child, ChildStderr, Command};
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, watch};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

#[cfg(windows)]
use super::options::Questions;
use super::options::{ASKS, FIXED, NEW, Route, answers};
use super::{asks, host::Host};
use crate::web::identity::{Stream, secure_here};

/// `ssh` and the program of a `ProxyCommand` can end in this time.
const END: Duration = Duration::from_secs(2);
/// The time until the server answered. A person who types a password has more.
const SILENT_TIME: Duration = Duration::from_secs(45);
const ASKING_TIME: Duration = Duration::from_secs(600);
/// `sshd` refuses some of more than 10 connections that did not sign in yet.
const MOST_STARTING: usize = 4;
/// The server closes a connection after 10 seconds without a request.
const FRESH: Duration = Duration::from_secs(5);
const BUFFER: usize = 64 << 10;
/// The most bytes of the first answer.
const MOST_ANSWER: usize = 8 << 10;
/// It has no secret, and the server answers it to everybody.
const HELLO: &[u8] = b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";

pub struct Way {
    program: PathBuf,
    arguments: Vec<OsString>,
    host: Host,
    asks: bool,
    /// The folder of the program that answers the questions of `ssh`.
    answers: Option<PathBuf>,
    connector: Option<TlsConnector>,
    /// One question at a time, or a few that ask nothing.
    starting: Semaphore,
    /// The connection that showed that there is a way.
    first: Mutex<Option<(Stream, Instant)>>,
    is_over: watch::Sender<bool>,
    /// Each `ssh` lives here, because a command has more than one runtime. `None` only in the drop.
    runtime: Option<Runtime>,
}

impl Way {
    /// Returns when the server answered. With a terminal, `ssh` can ask the person for a password.
    pub fn open(
        program: PathBuf,
        route: Route,
        connector: Option<TlsConnector>,
        asks: bool,
    ) -> Result<Arc<Self>> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ssh")
            .enable_all()
            .build()?;
        let knows_new = runtime.block_on(async {
            let mut knows = Command::new(&program);
            knows.args(["-o", NEW, "-V"]);
            knows.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            hide(&mut knows);
            knows.status().await.is_ok_and(|status| status.success())
        });
        let way = Arc::new(Self {
            arguments: arguments(&route, asks, knows_new)?,
            program,
            asks,
            connector,
            starting: Semaphore::new(if asks { 1 } else { MOST_STARTING }),
            first: Mutex::default(),
            is_over: watch::Sender::new(false),
            host: route.host,
            answers: route.asks,
            runtime: Some(runtime),
        });
        let first = way.runtime()?.block_on(async { timeout(way.patience(), way.start()).await });
        let first = first.ok().context("the time was over").flatten().with_context(|| {
            format!("there is no connection to port {} through SSH to {}", route.port, way.host)
        })?;
        *way.first.lock().unwrap_or_else(PoisonError::into_inner) = Some((first, Instant::now()));
        Ok(way)
    }

    fn runtime(&self) -> Result<&Runtime> {
        self.runtime.as_ref().context("the connection ended")
    }

    /// The most time that [`Self::connect`] can need.
    pub fn patience(&self) -> Duration {
        if self.asks { ASKING_TIME } else { SILENT_TIME }
    }

    /// A connection to the server, which answered through it already.
    pub async fn connect(&self) -> Result<Stream> {
        let first = self.first.lock().unwrap_or_else(PoisonError::into_inner).take();
        match first {
            Some((stream, since)) if since.elapsed() < FRESH => Ok(stream),
            _ => self.start().await,
        }
    }

    async fn start(&self) -> Result<Stream> {
        let _place = self.starting.acquire().await?;
        ensure!(!self.is_over(), self.lost());
        let mut ssh = Command::new(&self.program);
        ssh.args(&self.arguments).kill_on_drop(true);
        ssh.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(folder) = &self.answers {
            asks::prepare(folder, |name, value| {
                ssh.env(name, value);
            })?;
            hide(&mut ssh);
        } else if !self.asks {
            // No question in a window either.
            ssh.env_remove("SSH_ASKPASS").env("SSH_ASKPASS_REQUIRE", "never");
            hide(&mut ssh);
        }
        let (mut here, there) = duplex(BUFFER);
        let is_good = Arc::new(AtomicBool::new(false));
        let runtime = self.runtime()?;
        let mut ssh = {
            let _runtime = runtime.enter();
            ssh.spawn().context("cannot start ssh")?
        };
        let refuses = runtime.spawn(tell(ssh.stderr.take()));
        runtime.spawn(carry(ssh, there, Arc::clone(&is_good), self.is_over.clone()));
        let stream = async {
            let stream: Stream = match &self.connector {
                Some(connector) => secure_here(connector, here).await?,
                None => {
                    hello(&mut here).await?;
                    Box::new(here)
                }
            };
            Ok(stream)
        };
        match stream.await {
            Ok(stream) => {
                is_good.store(true, Ordering::SeqCst);
                Ok(stream)
            }
            // Then the bytes never came to the server, so its own error would lead the person to the wrong place.
            Err(_) if matches!(timeout(END, refuses).await, Ok(Ok(true))) => {
                bail!("{} did not accept this SSH user with this password or key", self.host)
            }
            Err(error) => Err(error),
        }
    }

    pub fn is_over(&self) -> bool {
        *self.is_over.borrow()
    }

    /// Waits until a connection breaks.
    pub async fn end(&self) {
        let mut is_over = self.is_over.subscribe();
        // The sender is in this value, so it is there.
        let _ = is_over.wait_for(|is_over| *is_over).await;
    }

    pub fn lost(&self) -> anyhow::Error {
        anyhow::anyhow!("the SSH connection to {} ended", self.host)
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        // This drops each `ssh`, which ends it. A usual drop would wait, and a task must not.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// Without this, Windows opens a window with a terminal for each program.
fn hide(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(crate::console::NO_WINDOW);
    #[cfg(not(windows))]
    let _ = command;
}

/// Carries the bytes between a connection and its `ssh`, and ends both.
async fn carry(
    mut ssh: Child,
    there: DuplexStream,
    is_good: Arc<AtomicBool>,
    is_over: watch::Sender<bool>,
) {
    let (Some(mut input), Some(mut output)) = (ssh.stdin.take(), ssh.stdout.take()) else { return };
    let (mut from, mut to) = split(there);
    let is_closed_here = {
        let up = async {
            let _ = copy(&mut from, &mut input).await;
        };
        let down = async {
            let _ = copy(&mut output, &mut to).await;
        };
        tokio::pin!(up, down);
        tokio::select! {
            () = &mut up => true,
            () = &mut down => false,
        }
    };
    // `ssh` sees the end of its input, and the other side the end of the connection.
    drop(input);
    drop(output);
    let ended = timeout(END, ssh.wait()).await;
    if ended.is_err() {
        let _ = ssh.kill().await;
    }
    // When the server closes a connection, `ssh` ends without an error.
    let is_fine = matches!(ended, Ok(Ok(status)) if status.success());
    if !is_closed_here && !is_fine && is_good.load(Ordering::SeqCst) {
        is_over.send_replace(true);
    }
    // After the way is over, so who sees the end of the connection also finds the reason.
    drop((from, to));
}

/// Gives the errors of `ssh` to the errors of this program. Returns whether the other computer refused the person.
async fn tell(errors: Option<ChildStderr>) -> bool {
    let Some(mut errors) = errors else { return false };
    let (mut text, mut part) = (Vec::new(), [0; 4096]);
    while let Ok(size @ 1..) = errors.read(&mut part).await {
        let _ = std::io::stderr().write_all(&part[..size]);
        if text.len() < BUFFER {
            text.extend_from_slice(&part[..size]);
        }
    }
    String::from_utf8_lossy(&text).contains("Permission denied (")
}

/// Asks the server for a sign of life. The connection stays open after it.
async fn hello(stream: &mut DuplexStream) -> Result<()> {
    stream.write_all(HELLO).await?;
    let mut answer = Vec::new();
    let mut byte = [0];
    // Not one byte more, because the next one belongs to the next answer.
    while !answer.ends_with(b"\r\n\r\n") {
        ensure!(answer.len() < MOST_ANSWER, "the program at this port is not honk serve");
        stream.read_exact(&mut byte).await.context("nothing answers at this port")?;
        answer.push(byte[0]);
    }
    let head = std::str::from_utf8(&answer).unwrap_or_default().to_ascii_lowercase();
    let size = head.lines().find_map(|line| line.strip_prefix("content-length:"));
    let size = size.and_then(|size| size.trim().parse::<usize>().ok());
    match size {
        Some(size) if size <= MOST_ANSWER && head.starts_with("http/1.1 200 ") => {
            stream.read_exact(&mut vec![0; size]).await?;
            Ok(())
        }
        _ => bail!("the program at this port is not honk serve, or it needs --server-cert"),
    }
}

fn arguments(route: &Route, asks: bool, knows_new: bool) -> Result<Vec<OsString>> {
    let mut all: Vec<OsString> = vec!["-T".into()];
    // A forwarding of the configuration would open a port here.
    let own = ["ClearAllForwardings=yes", "ConnectTimeout=30"];
    let asks = if route.asks.is_some() { &ASKS } else { answers(asks) };
    for option in FIXED.iter().chain(&own).chain(asks).chain(knows_new.then_some(&NEW)) {
        all.extend(["-o".into(), (*option).into()]);
    }
    all.extend(["-W".into(), route.target().into()]);
    all.extend(route.end()?);
    Ok(all)
}

/// The `ssh.exe` of Windows, or the first one in a full path of `PATH`. A relative one, or the folder of
/// the command, can be a folder of somebody else.
#[cfg(windows)]
pub fn find_ssh() -> Result<PathBuf> {
    let system = env::var_os("SystemRoot").map(PathBuf::from);
    let own = system.map(|system| system.join("System32").join("OpenSSH"));
    let path = env::var_os("PATH").unwrap_or_default();
    let all = own.into_iter().chain(env::split_paths(&path));
    let mut all = all.filter(|folder| folder.is_absolute()).map(|folder| folder.join("ssh.exe"));
    all.find(|path| path.is_file()).context(
        "there is no ssh.exe. In the settings of Windows, open Optional features and add the \
         OpenSSH Client",
    )
}

/// Whether `ssh` can ask the person.
#[cfg(windows)]
pub fn can_ask(questions: Questions, has_terminal: bool) -> bool {
    questions == Questions::Terminal && has_terminal
}

#[cfg(all(test, unix))]
#[path = "pipe_tests.rs"]
mod tests;
