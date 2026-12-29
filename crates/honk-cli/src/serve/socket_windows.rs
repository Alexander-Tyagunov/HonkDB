//! What stands in the place of a Unix socket on Windows, see [`super::proof`].
//!
//! The server takes a free port of `127.0.0.1`, and writes its number and a new secret to a private
//! file. The file is in the profile of the person and not in the folder of the option, because a
//! folder on another disk can be open to everybody. Its name is the hash of the path of the folder.

use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, TcpListener as StdListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use honk_views::files::{open_usual, private, replace_with, with_suffix};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};

use crate::folder;
use crate::serve::proof::Proof;
use crate::token::{hash, hex, random, unhex};

pub type Stream = TcpStream;

/// The time for the proof. Both programs are on this computer.
const PROOF_TIME: Duration = Duration::from_secs(5);
/// The connections that did not prove themselves yet. Another user can only keep new ones out for a time.
const MOST_WAITING: usize = 64;
const ROOM_TIME: Duration = Duration::from_millis(100);

/// The content of the private file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    port: u16,
    secret: String,
}

pub struct Socket {
    ready: Mutex<mpsc::Receiver<Stream>>,
    work: AbortHandle,
    path: PathBuf,
    /// It is free only when the server is gone, also after a crash.
    lock: File,
}

/// The private file for a folder that is there.
fn place(dir: &Path) -> Result<PathBuf> {
    let full = fs::canonicalize(dir).with_context(|| format!("cannot open {}", dir.display()))?;
    let name = hash(&full.as_os_str().to_string_lossy());
    Ok(folder::own()?.join(format!("socket-{name}.json")))
}

impl Socket {
    #[allow(clippy::unused_async, reason = "the socket of Unix waits")]
    pub async fn new(dir: &Path) -> Result<Self> {
        Self::take(dir)
    }

    /// Makes the folder `dir` when it is not there. The caller has the lock of the database already.
    pub fn take(dir: &Path) -> Result<Self> {
        match fs::create_dir(dir) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                return Err(error).with_context(|| format!("cannot make {}", dir.display()));
            }
            _ => {}
        }
        let path = place(dir)?;
        let lock = with_suffix(&path, ".server");
        let lock = private().create(true).truncate(false).open(&lock)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => bail!("another server uses {}", dir.display()),
            Err(TryLockError::Error(error)) => return Err(error).context("cannot lock a file"),
        }
        let listener = StdListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let secret = random::<32>()?;
        let known = Known { port: listener.local_addr()?.port(), secret: hex(&secret) };
        replace_with(&path, |_| Ok(known), |_| Ok(()))?;
        let (send, ready) = mpsc::channel(MOST_WAITING);
        let work = tokio::spawn(accept(listener, Arc::new(Proof::new(&secret)), send));
        Ok(Self { ready: Mutex::new(ready), work: work.abort_handle(), path, lock })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Gives only connections of programs that know the secret.
    pub fn poll_accept(&self, context: &mut Context<'_>) -> Poll<io::Result<Stream>> {
        let mut ready = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        ready.poll_recv(context).map(|stream| stream.ok_or_else(|| ErrorKind::BrokenPipe.into()))
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.work.abort();
        let _ = fs::remove_file(&self.path);
        let _ = self.lock.unlock();
    }
}

async fn accept(listener: TcpListener, proof: Arc<Proof>, send: mpsc::Sender<Stream>) {
    let places = Arc::new(Semaphore::new(MOST_WAITING));
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            // Usually there are too many open files.
            sleep(ROOM_TIME).await;
            continue;
        };
        // Without a free place, the new connection closes.
        let Ok(place) = Arc::clone(&places).try_acquire_owned() else { continue };
        let (proof, send) = (Arc::clone(&proof), send.clone());
        tokio::spawn(async move {
            let _place = place;
            let _ = stream.set_nodelay(true);
            if matches!(timeout(PROOF_TIME, proof.serve(&mut stream)).await, Ok(Ok(()))) {
                let _ = send.send(stream).await;
            }
        });
    }
}

/// Connects to the server of a folder, and lets it prove that it knows the secret.
///
/// The kinds of the errors are those of a Unix socket: nothing is there, or nobody answers. After a
/// crash of the server, its port can belong to another program, which cannot prove anything.
pub async fn connect(dir: &Path) -> Result<Stream> {
    let none = || format!("there is no server at {}", dir.display());
    let path = place(dir).with_context(none)?;
    let file = open_usual(&path)?.ok_or_else(|| io::Error::new(ErrorKind::NotFound, none()))?;
    let known: Known = serde_json::from_reader(file)
        .with_context(|| format!("{} has a wrong content", path.display()))?;
    let secret = unhex(&known.secret).and_then(|secret| <[u8; 32]>::try_from(secret).ok());
    let secret = secret.with_context(|| format!("{} has a wrong content", path.display()))?;
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, known.port)).await.with_context(none)?;
    stream.set_nodelay(true)?;
    let proof = Proof::new(&secret);
    let proved = timeout(PROOF_TIME, proof.connect(&mut stream)).await;
    let proved = proved.context("the server does not answer")?;
    proved.map_err(|error| io::Error::new(ErrorKind::ConnectionRefused, format!("{error:#}")))?;
    Ok(stream)
}
