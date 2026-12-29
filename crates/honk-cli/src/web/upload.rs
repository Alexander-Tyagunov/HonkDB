//! Files on their way to and from the process that reads and writes them, see [`super::files`].

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::StatusCode;
use hyper::body::{Body, Incoming};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout, timeout_at};

use super::api::{broken, not_valid};
use super::files::Work;
use super::limits::Stop;
use super::memory::Memory;
use super::people::{self, People};
use super::route::{Reply, Step};
use crate::names;
use crate::token::{hex, random};

/// The files of all people at one time, from the first byte of an upload to the last of an answer.
const TURNS: usize = 4;
/// The files that come from the database server at one time, for previews and again for downloads.
const READS: usize = 3;
/// The memory for the files of all previews, and again for those of all downloads, until the browsers
/// have them. Answers to queries have their own memory, so a slow browser never stops a query.
const READ_MEMORY: usize = 128 << 20;
/// The processes at one time. Each one can need a processor and much memory.
const PROCESSES: usize = 2;
const WAIT: Duration = Duration::from_secs(10);
/// A person who cancels and starts again can be here before the server sees the end of the first
/// request.
const PERSON_WAIT: Duration = Duration::from_secs(1);
/// The clock for one process.
const PROCESS_TIME: Duration = Duration::from_secs(90);
/// The first line of an upload. It can have a recipe.
const MOST_HEAD: usize = 1 << 20;
/// The time for an upload, and one second more for each [`PER_SECOND`] bytes that arrived.
const TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
const PER_SECOND: u64 = 512 << 10;
/// The time without a new byte.
const IDLE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// These bytes go to the disk together.
const PART: usize = 256 << 10;
const MOST_ERROR: u64 = 16 << 10;

/// The places for files.
pub struct Files {
    /// This program, which runs again for each file.
    program: PathBuf,
    /// For an import, an export and a change of the file of a record.
    pub turns: Turns,
    /// For the files of records that people read. They wait for no import, and not for each other.
    pub previews: Reads,
    pub downloads: Reads,
    processes: Arc<Semaphore>,
}

/// The limits for files of records on their way to the browsers.
pub struct Reads {
    pub turns: Turns,
    pub memory: Memory,
}

/// Places for files on their way.
pub struct Turns {
    places: Arc<Semaphore>,
    /// The people with a file on its way.
    people: People,
}

/// The place of one person. A person has at most one, so nobody can take the places of the others.
pub struct Turn {
    _person: people::Work,
    place: Option<OwnedSemaphorePermit>,
}

impl Turn {
    /// Gives the place to the next person. This one still has a file on its way.
    pub fn free_place(&mut self) {
        self.place = None;
    }
}

/// A process that ends together with this value. Its place is free only when the system has removed
/// the process.
pub struct Running {
    pub input: Option<ChildStdin>,
    output: Option<ChildStdout>,
    errors: Option<ChildStderr>,
    end: JoinHandle<io::Result<ExitStatus>>,
    /// The end of this value stops the process.
    _stop: oneshot::Sender<()>,
}

impl Files {
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            turns: Turns::new(TURNS),
            previews: Reads::new(),
            downloads: Reads::new(),
            processes: Arc::new(Semaphore::new(PROCESSES)),
        }
    }

    pub async fn enter(&self, name: &str) -> Step<Turn> {
        self.turns.enter(name).await
    }

    /// Starts the process. It gets nothing from this one but the two streams.
    pub async fn start(&self, work: Work, input: Stdio, output: Stdio) -> Step<Running> {
        let place = timeout(WAIT, Arc::clone(&self.processes).acquire_owned()).await;
        let place = place.ok().and_then(Result::ok).ok_or_else(Reply::busy)?;
        let mut command = Command::new(&self.program);
        command.args(["web-file", work.name()]).env_clear().current_dir("/");
        if work == Work::Write {
            // The writer for Excel files keeps the rows in a file without a name.
            let folder = for_files().map_err(|error| broken(&error.to_string()))?;
            command.env(if cfg!(windows) { "TMP" } else { "TMPDIR" }, folder);
        }
        // Without its own folder, Windows cannot load all its parts into the process.
        #[cfg(windows)]
        if let Some(system) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system);
        }
        #[cfg(windows)]
        command.creation_flags(crate::console::NO_WINDOW);
        command.stdin(input).stdout(output).stderr(Stdio::piped()).kill_on_drop(true);
        let child = command.spawn();
        let mut child =
            child.map_err(|error| broken(&format!("cannot start the file process: {error}")))?;
        let (input, output, errors) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (stop, stopped) = oneshot::channel();
        let end = tokio::spawn(keep(child, place, stopped));
        Ok(Running { input, output, errors, end, _stop: stop })
    }

    /// Runs the process on a file with a job, and returns what it wrote. An answer with more than
    /// `most` bytes ends the process.
    pub async fn read(&self, file: File, most: usize) -> Step<Vec<u8>> {
        let mut running = self.start(Work::Read, file.into(), Stdio::piped()).await?;
        let (Some(output), Some(errors)) = (running.output.take(), running.errors.take()) else {
            return Err(broken("the file process has no output"));
        };
        let work = async {
            // Both at the same time: a full pipe would stop the process.
            let (output, errors) =
                tokio::join!(take(output, most as u64 + 1), take(errors, MOST_ERROR));
            let output = output?;
            if output.len() > most {
                return Ok((None, errors?, output));
            }
            io::Result::Ok((Some(running.status().await?), errors?, output))
        };
        let done = timeout(PROCESS_TIME, work).await.map_err(|_| too_slow(Work::Read))?;
        let (status, errors, output) =
            done.map_err(|error| broken(&format!("the file process stopped: {error}")))?;
        let Some(status) = status else {
            // The limit can be a little below a whole number.
            let most = most.div_ceil(1 << 20);
            let message = format!("The file has more than about {most} MiB of records.");
            return Err(with_hint(&message, "Split it into smaller files."));
        };
        check(Work::Read, status, &errors)?;
        Ok(output)
    }
}

impl Reads {
    fn new() -> Self {
        Self { turns: Turns::new(READS), memory: Memory::of_files(READ_MEMORY) }
    }
}

impl Turns {
    fn new(most: usize) -> Self {
        Self { places: Arc::new(Semaphore::new(most)), people: People::new(1) }
    }

    pub async fn enter(&self, name: &str) -> Step<Turn> {
        // The person comes first, so a second request of one person takes no place while it waits.
        let end = Instant::now() + PERSON_WAIT;
        let person = loop {
            if let Some(person) = self.people.enter(name) {
                break person;
            }
            if Instant::now() >= end {
                let message = "Another file of this account is still on its way. Wait for it.";
                return Err(Reply::error(StatusCode::CONFLICT, message));
            }
            sleep(Duration::from_millis(20)).await;
        };
        let place = timeout(WAIT, Arc::clone(&self.places).acquire_owned()).await;
        let place = place.ok().and_then(Result::ok).ok_or_else(Reply::busy)?;
        Ok(Turn { _person: person, place: Some(place) })
    }
}

impl Running {
    /// Waits for the end after the caller closed the input.
    pub async fn end(mut self) -> Step<()> {
        let Some(errors) = self.errors.take() else {
            return Err(broken("the file process has no output"));
        };
        let work =
            async { io::Result::Ok((take(errors, MOST_ERROR).await?, self.status().await?)) };
        let done = timeout(PROCESS_TIME, work).await.map_err(|_| too_slow(Work::Write))?;
        let (errors, status) =
            done.map_err(|error| broken(&format!("the file process stopped: {error}")))?;
        check(Work::Write, status, &errors)
    }

    async fn status(&mut self) -> io::Result<ExitStatus> {
        (&mut self.end).await.map_err(io::Error::other)?
    }
}

/// Holds the place of a process until the system has removed it. The process ends by itself, or when
/// `stopped` says that nobody needs it any more.
async fn keep(
    mut child: Child,
    _place: OwnedSemaphorePermit,
    stopped: oneshot::Receiver<()>,
) -> io::Result<ExitStatus> {
    tokio::select! {
        status = child.wait() => return status,
        _ = stopped => {}
    }
    child.kill().await?;
    child.wait().await
}

async fn take(from: impl AsyncRead + Unpin, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    from.take(most).read_to_end(&mut bytes).await?;
    Ok(bytes)
}

/// The file is good, so the person must not look for a fault in it.
fn too_slow(work: Work) -> Reply {
    match work {
        Work::Read => with_hint(
            "It took too long to read this file.",
            "Use a smaller file, or a file with fewer columns.",
        ),
        Work::Write => with_hint(
            "It took too long to write the file.",
            "Export fewer records or fewer columns with a query.",
        ),
    }
}

/// The system stopped the process at the limit for the processor, see [`super::limits`].
#[cfg(unix)]
fn is_too_slow(status: ExitStatus) -> bool {
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    signal == Some(rustix::process::Signal::XCPU.as_raw())
}

#[cfg(not(unix))]
fn is_too_slow(_: ExitStatus) -> bool {
    false
}

/// An error about the content of a file.
pub fn with_hint(message: &str, hint: &str) -> Reply {
    let body = json!({ "error": { "code": "file_refused", "message": message, "hint": hint } });
    let reply = Reply::error(StatusCode::UNPROCESSABLE_ENTITY, message);
    Reply { body: body.to_string().into(), ..reply }
}

/// The process explains its own errors. Without an explanation, the system stopped it, or the file
/// broke its reader. The log gets no part of the file.
fn check(work: Work, status: ExitStatus, errors: &[u8]) -> Step<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Explained {
        message: String,
        hint: Option<String>,
    }
    if status.success() {
        return Ok(());
    }
    if let Some(stop) = Stop::of(status.code()) {
        return Err(broken(&format!("the file process read nothing: {}", stop.reason())));
    }
    if is_too_slow(status) {
        crate::log::error("the file process needed too much time of the processor");
        return Err(too_slow(work));
    }
    match serde_json::from_slice::<Explained>(errors) {
        Ok(error) => Err(with_hint(&error.message, error.hint.as_deref().unwrap_or_default())),
        Err(_) => {
            crate::log::error(&format!("the file process ended with {status}"));
            Err(match work {
                Work::Read => with_hint(
                    "This file cannot be read.",
                    "It can be damaged, or need too much memory.",
                ),
                Work::Write => with_hint(
                    "The file cannot be written.",
                    "It can be larger than 256 MiB. Export fewer records with a query.",
                ),
            })
        }
    }
}

/// The folder for files without a name. On Windows, the temporary folder can be open to everybody.
fn for_files() -> io::Result<PathBuf> {
    #[cfg(not(windows))]
    return Ok(std::env::temp_dir());
    #[cfg(windows)]
    crate::folder::own().map_err(io::Error::other)
}

/// Makes a file that only this process has. It has no name from here on, so nothing stays on the
/// disk when the program ends, also when it is killed.
pub fn unnamed_file() -> io::Result<File> {
    let name = random::<16>().map_err(io::Error::other)?;
    let path = for_files()?.join(format!("honk-web-{}", hex(&name)));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    fs::remove_file(&path)?;
    Ok(file)
}

/// A number of bytes without a rounded value. The page writes the same limit in the same way.
fn in_words(bytes: u64) -> String {
    match bytes {
        1.. if bytes.is_multiple_of(1 << 20) => format!("{} MiB", bytes >> 20),
        1.. if bytes.is_multiple_of(1 << 10) => format!("{} KiB", bytes >> 10),
        _ => format!("{bytes} bytes"),
    }
}

/// Reads an upload: one line of JSON, and then at most `most` bytes of the file.
pub async fn receive<T: DeserializeOwned>(mut body: Incoming, most: u64) -> Step<(T, File)> {
    let too_large = || {
        let message = format!("A file can have at most {} here.", in_words(most));
        Reply::error(StatusCode::PAYLOAD_TOO_LARGE, &message)
    };
    if body.size_hint().lower() > most + MOST_HEAD as u64 {
        return Err(too_large());
    }
    let late = |_| Reply::error(StatusCode::REQUEST_TIMEOUT, "The file did not arrive in time.");
    let no_disk = |error: io::Error| broken(&format!("cannot store an upload: {error}"));
    let (mut head, mut file) = (None, unnamed_file().map_err(no_disk)?);
    let (mut part, mut size) = (Vec::new(), 0_u64);
    let end = Instant::now() + TIME;
    loop {
        let limit = end + Duration::from_secs(size / PER_SECOND);
        let frame = timeout_at(limit.min(Instant::now() + IDLE), body.frame()).await;
        let Some(frame) = frame.map_err(late)? else { break };
        let Ok(data) = frame.map_err(|_| not_valid())?.into_data() else { continue };
        size += data.len() as u64;
        if size > most + MOST_HEAD as u64 {
            return Err(too_large());
        }
        part.extend_from_slice(&data);
        if head.is_none() {
            let Some(line) = part.iter().position(|byte| *byte == b'\n') else {
                if part.len() > MOST_HEAD {
                    return Err(not_valid());
                }
                continue;
            };
            let rest = part.split_off(line + 1);
            names::check(&part).map_err(|_| not_valid())?;
            head = Some(serde_json::from_slice(&part).map_err(|_| not_valid())?);
            part = rest;
        }
        if part.len() >= PART {
            (file, part) = store(file, part).await.map_err(no_disk)?;
        }
    }
    let head = head.ok_or_else(not_valid)?;
    let (file, _) = store(file, part).await.map_err(no_disk)?;
    if file.metadata().map_err(no_disk)?.len() > most {
        return Err(too_large());
    }
    Ok((head, file))
}

/// Writes in a thread that can wait for the disk, and returns the empty buffer.
async fn store(mut file: File, mut part: Vec<u8>) -> io::Result<(File, Vec<u8>)> {
    let task = tokio::task::spawn_blocking(move || {
        file.write_all(&part)?;
        part.clear();
        Ok((file, part))
    });
    task.await.map_err(io::Error::other)?
}
