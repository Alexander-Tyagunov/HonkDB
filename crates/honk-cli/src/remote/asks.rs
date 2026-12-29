//! The answers to the questions of `ssh`, for the desktop app.
//!
//! `ssh` has no terminal there. For each question, it starts the program in `SSH_ASKPASS` with the text of the
//! question. This is `honk` itself, which finds the folder with a private socket in [`FOLDER`], gives the
//! question to the program that started `ssh`, and prints its answer.
//!
//! - The password goes only to the computer of the connection. A computer on the way, as with `ProxyJump`,
//!   does not get it.
//! - The passphrase of a key stays on this computer. It answers only a question that names a private key here. `ssh` puts
//!   the user and the computer before each question that comes from the other side. Versions before 8.5 do not, so with a
//!   selected key no such question can come, see [`super::options::Route::end`].
//! - The key of a new computer needs the yes of the person to exactly this key. The answer is its
//!   fingerprint, so `ssh` compares it again.
//!
//! No secret is in an argument, a variable or a file.

use std::borrow::Cow;
use std::env;
use std::ffi::{OsStr, OsString};
#[cfg(any(unix, test))]
use std::fs;
use std::fs::File;
use std::future::poll_fn;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Runtime;
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::host::Host;
use super::reach::Unknown;
use super::tunnel::find_ssh;
use crate::folder::Folder;
#[cfg(unix)]
use crate::serve::socket::HOST as SOCKET;
use crate::serve::socket::Socket;
use crate::web::identity::Server;

/// The variable with the folder of the socket.
const FOLDER: &str = "HONK_ASKS";
/// The most bytes of a question or an answer.
const MOST: u64 = 16 << 10;
const TIME: Duration = Duration::from_secs(10);

/// What the program knows about the connection.
pub struct Answers {
    /// The password at the other computer, or the passphrase of the key. It can be empty.
    pub secret: Zeroizing<String>,
    /// The person selected a key, so the secret is only for it.
    pub has_key: bool,
    /// The names of the other computer.
    pub names: Vec<String>,
    /// The fingerprint of the key of a new computer that the person accepted.
    pub trusted: Option<String>,
    /// The way itself proves the computer, so its first key is good. `ssh` keeps it, and refuses another one later.
    pub takes_new: bool,
}

pub struct Asks {
    folder: Folder,
    open: Arc<Mutex<Option<Unknown>>>,
    gave_password: Arc<AtomicBool>,
    /// `None` only in the drop.
    runtime: Option<Runtime>,
}

impl Asks {
    pub fn start(answers: Answers) -> Result<Self> {
        let folder = Folder::of_command()?;
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?;
        let socket = runtime.block_on(Socket::new(&folder))?;
        let open = Arc::<Mutex<Option<Unknown>>>::default();
        let shared = Arc::clone(&open);
        let gave_password = Arc::<AtomicBool>::default();
        let gave = Arc::clone(&gave_password);
        runtime.spawn(async move {
            while let Ok(mut stream) = poll_fn(|context| socket.poll_accept(context)).await {
                let work = async {
                    let question = read(&mut stream).await?;
                    match answers.answer(&question) {
                        Ok(answer) => {
                            if answers.is_for_password(&question) {
                                gave.store(true, Ordering::Release);
                            }
                            stream.write_all(answer.as_bytes()).await?;
                        }
                        Err(unknown) => {
                            let mut open = shared.lock().unwrap_or_else(PoisonError::into_inner);
                            *open = Some(unknown.after(open.take()));
                        }
                    }
                    stream.shutdown().await?;
                    anyhow::Ok(())
                };
                // Without an answer, `ssh` ends and says why.
                let _ = timeout(TIME, work).await;
            }
        });
        Ok(Self { folder, open, gave_password, runtime: Some(runtime) })
    }

    pub fn folder(&self) -> PathBuf {
        self.folder.to_path_buf()
    }

    /// Whether the secret went to the other computer as the password of the person there.
    pub fn gave_password(&self) -> bool {
        self.gave_password.load(Ordering::Acquire)
    }

    /// The last question without an answer.
    pub fn open(&self) -> Option<Unknown> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Drop for Asks {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Unknown {
    /// `ssh` goes on without a key whose passphrase it did not get, and asks for a password. The person must see both.
    fn after(self, before: Option<Self>) -> Self {
        match (self, before) {
            (Self::Secret { question, key: None }, Some(Self::Secret { key, .. })) => {
                Self::Secret { question, key }
            }
            (last, _) => last,
        }
    }
}

impl Answers {
    fn answer(&self, question: &str) -> Result<Cow<'_, str>, Unknown> {
        if let Some(key) = new_computer(question) {
            return match &self.trusted {
                Some(trusted) if *trusted == key => Ok(trusted.into()),
                _ if self.takes_new => Ok(key.into()),
                _ => Err(Unknown::Computer { fingerprint: key, question: question.to_owned() }),
            };
        }
        if (is_for_key(question) || self.is_for_password(question)) && !self.secret.is_empty() {
            return Ok(self.secret.as_str().into());
        }
        let key = key_in(question).map(str::to_owned);
        Err(Unknown::Secret { question: question.trim().to_owned(), key })
    }

    fn is_for_password(&self, question: &str) -> bool {
        !self.has_key && self.is_password(question)
    }

    /// `anna@db's password: ` comes from `ssh`. With `(anna@db) ` at the start, the other computer wrote the rest.
    fn is_password(&self, question: &str) -> bool {
        let is_ours = |at: &str| {
            let (_, name) = at.rsplit_once('@').unwrap_or_default();
            self.names.iter().any(|known| known.eq_ignore_ascii_case(name))
        };
        if let Some((at, rest)) = question.strip_prefix('(').and_then(|text| text.split_once(") "))
        {
            return is_ours(at) && rest.to_ascii_lowercase().contains("password");
        }
        question.trim_end().strip_suffix("'s password:").is_some_and(is_ours)
    }
}

/// Whether `ssh` asks for the passphrase of a private key that is here. It shows at most 100 bytes of the path.
pub fn is_for_key(question: &str) -> bool {
    key_in(question).is_some()
}

fn key_in(question: &str) -> Option<&str> {
    let path = question.strip_prefix("Enter passphrase for key '")?;
    let path = path.trim_end().strip_suffix("':")?;
    let file = Path::new(path);
    let is_key = file.is_absolute() && (is_private_key(file) || path.len() >= 99 && is_start(file));
    is_key.then_some(path)
}

/// Whether the name of a private key begins with this path.
fn is_start(path: &Path) -> bool {
    let (Some(folder), Some(start)) = (path.parent(), path.file_name()) else { return false };
    let Ok(files) = folder.read_dir() else { return false };
    let start = start.to_string_lossy();
    files.flatten().any(|file| {
        file.file_name().to_string_lossy().starts_with(&*start) && is_private_key(&file.path())
    })
}

/// Another computer can know the name of a file that each computer has, but not the name of a private key.
/// Each format that `ssh` reads has this line. Other text can come before it.
fn is_private_key(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(file) = File::open(path) else { return false };
    let mut start = Zeroizing::new(Vec::new());
    if file.take(MOST).read_to_end(&mut start).is_err() {
        return false;
    }
    start.split(|byte| *byte == b'\n').any(|line| {
        let line = line.trim_ascii_end();
        line.starts_with(b"-----BEGIN ") && line.ends_with(b"PRIVATE KEY-----")
    })
}

/// The fingerprint in the question about the key of a new computer.
fn new_computer(question: &str) -> Option<String> {
    if !question.contains("(yes/no") {
        return None;
    }
    let is_sign = |c: char| c.is_ascii_alphanumeric() || "+/=".contains(c);
    let rest = &question[question.find("SHA256:")? + 7..];
    let end = rest.find(|c| !is_sign(c)).unwrap_or(rest.len());
    Some(format!("SHA256:{}", &rest[..end]))
}

/// The names of a computer: the one of the person, and the ones in the configuration of `ssh`.
pub fn names(host: &Host, has_settings: bool) -> Result<Vec<String>> {
    if !has_settings {
        return Ok(vec![host.name.clone()]);
    }
    let mut names = vec![host.name.clone()];
    let mut ssh = Command::new(find_ssh()?);
    ssh.arg("-G").args(["--", &host.target()]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut ssh, crate::console::NO_WINDOW);
    let output = ssh.output().context("cannot start ssh")?;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(("hostname" | "hostkeyalias", name)) = line.trim().split_once(' ') {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// The variables that `ssh` needs.
pub fn prepare(folder: &Path, mut set: impl FnMut(&OsStr, &OsStr)) -> Result<()> {
    set(OsStr::new("SSH_ASKPASS"), env::current_exe()?.as_os_str());
    set(OsStr::new("SSH_ASKPASS_REQUIRE"), OsStr::new("force"));
    set(OsStr::new(FOLDER), folder.as_os_str());
    if env::var_os("DISPLAY").is_none() {
        // Older versions ask no program without it.
        set(OsStr::new("DISPLAY"), OsStr::new(":0"));
    }
    Ok(())
}

/// After a program that ended by force. No other files are removed.
#[cfg(unix)]
pub fn remove(folder: &Path) {
    for name in [SOCKET, "honk.lock"] {
        let _ = fs::remove_file(folder.join(name));
    }
    let _ = fs::remove_dir(folder);
}

/// What `honk` does when `ssh` starts it with a question. `None` is each other start.
pub fn answer_ssh() -> Option<ExitCode> {
    let folder = env::var_os(FOLDER)?;
    let mut words = env::args_os().skip(1);
    let (question, None) = (words.next()?, words.next()) else { return None };
    Some(match ask(Path::new(&folder), &question) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    })
}

fn ask(folder: &Path, question: &OsString) -> Result<()> {
    let server = Server::socket(folder.to_owned())?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let answer = runtime.block_on(async {
        let mut stream = timeout(TIME, server.connect()).await??;
        stream.write_all(question.to_string_lossy().as_bytes()).await?;
        // A question has no zero.
        stream.write_all(b"\0").await?;
        stream.flush().await?;
        let mut answer = Zeroizing::new(Vec::with_capacity(MOST as usize));
        timeout(TIME, stream.take(MOST).read_to_end(&mut answer)).await??;
        anyhow::Ok(answer)
    })?;
    ensure!(!answer.is_empty(), "there is no answer");
    print(&answer, io::stdout().lock())
}

/// The bytes that `ssh` reads at most. It takes the first line, and does not look at the rest.
#[cfg(any(windows, test))]
const READS: usize = 1023;

/// `ssh.exe` reads until this program ends, or until it has [`READS`] bytes, and then asks Windows how the program
/// ended. When the end comes during the read, `ssh.exe` can lose this result, and it sends an empty password. So it
/// gets all bytes that it reads, and this program ends a moment later.
#[cfg(windows)]
fn print(answer: &[u8], mut out: impl Write) -> Result<()> {
    out.write_all(&full(answer))?;
    out.flush()?;
    std::thread::sleep(Duration::from_millis(100));
    Ok(())
}

#[cfg(not(windows))]
fn print(answer: &[u8], mut out: impl Write) -> Result<()> {
    out.write_all(answer)?;
    out.write_all(b"\n")?;
    Ok(out.flush()?)
}

/// The answer in a line, and empty lines up to [`READS`].
#[cfg(any(windows, test))]
fn full(answer: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut all = Zeroizing::new(Vec::with_capacity(READS.max(answer.len() + 1)));
    all.extend_from_slice(answer);
    all.push(b'\n');
    if all.len() < READS {
        all.resize(READS, b'\n');
    }
    all
}

async fn read(stream: &mut (impl AsyncRead + Unpin)) -> Result<String> {
    let mut question = Vec::new();
    let mut byte = [0];
    loop {
        stream.read_exact(&mut byte).await?;
        if byte == [0] {
            return Ok(String::from_utf8_lossy(&question).into_owned());
        }
        ensure!((question.len() as u64) < MOST, "the question is too long");
        question.push(byte[0]);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    const NEW: &str = "The authenticity of host 'db (10.0.0.1)' can't be established.\n\
        ED25519 key fingerprint is SHA256:abc+/9.\nThis key is not known by any other names.\n\
        Are you sure you want to continue connecting (yes/no/[fingerprint])? ";

    fn answers(has_key: bool, trusted: Option<&str>) -> Answers {
        let names = vec!["work".into(), "db.example.com".into()];
        Answers {
            secret: "marker".to_owned().into(),
            has_key,
            names,
            trusted: trusted.map(Into::into),
            takes_new: false,
        }
    }

    #[test]
    fn ssh_on_windows_gets_one_line_and_all_bytes_that_it_reads() {
        for length in [0, 1, 1021, 1022, 1023, 5000] {
            let answer = vec![b'x'; length];
            let all = full(&answer);
            assert_eq!(all.len(), READS.max(length + 1));
            assert_eq!(all.split(|byte| *byte == b'\n').next(), Some(&answer[..]));
        }
    }

    #[test]
    fn a_secret_goes_only_to_its_question() {
        let folder = Folder::of_command().unwrap();
        let ask = |name: &str, text: &str| {
            let file = folder.join(name);
            fs::write(&file, text).unwrap();
            format!("Enter passphrase for key '{:.100}': ", file.display())
        };
        let here = ask("id", "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaA\n");
        let on_windows = ask("rsa", "-----BEGIN ENCRYPTED PRIVATE KEY-----\r\nMII\r\n");
        let after_text = ask("pem", "Bag Attributes\n-----BEGIN RSA PRIVATE KEY-----\n");
        let long = ask(&"k".repeat(120), "-----BEGIN EC PRIVATE KEY-----\n");
        // Another computer knows the names of such files.
        let passwd = ask("passwd", "root:x:0:0:root:/root:/bin/sh\n");
        let public = ask("id.pub", "-----BEGIN PUBLIC KEY-----\n");
        let long_text = ask(&"t".repeat(120), "text\n");
        for (question, with_key, without) in [
            ("anna@db.example.com's password: ", false, true),
            ("(anna@db.example.com) Password: ", false, true),
            (&here, true, true),
            (&on_windows, true, true),
            (&after_text, true, true),
            (&long, true, true),
            (&passwd, false, false),
            (&public, false, false),
            (&long_text, false, false),
            // A server can write this text, but it does not know a file of this computer.
            ("Enter passphrase for key '/home/nobody/.ssh/not-here': ", false, false),
            ("Enter passphrase for the server: ", false, false),
            // A computer on the way, and texts of the other computer.
            ("anna@jump.example.com's password: ", false, false),
            ("(anna@jump.example.com) Password: ", false, false),
            ("(anna@db.example.com) Enter passphrase for key '/home/anna/.ssh/id': ", false, false),
            ("(anna@jump) x@db.example.com's password: ", false, false),
            ("(anna@db.example.com) Verification code: ", false, false),
            ("Password: ", false, false),
            (NEW, false, false),
        ] {
            for (has_key, expected) in [(true, with_key), (false, without)] {
                let answers = answers(has_key, None);
                let answer = answers.answer(question);
                assert_eq!(answer.is_ok_and(|a| a == "marker"), expected, "{question} {has_key}");
            }
        }
    }

    #[test]
    fn the_last_question_still_names_the_key_that_needs_a_passphrase() {
        let folder = Folder::of_command().unwrap();
        let file = folder.join("id");
        fs::write(&file, "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
        let path = file.display().to_string();
        let answers = Answers { secret: Zeroizing::default(), ..answers(false, None) };
        let first = answers.answer(&format!("Enter passphrase for key '{path}': ")).unwrap_err();
        let last = answers.answer("anna@db.example.com's password: ").unwrap_err();
        let expected =
            Unknown::Secret { question: "anna@db.example.com's password:".into(), key: Some(path) };
        assert_eq!(last.after(Some(first)), expected);
    }

    #[test]
    fn a_proved_computer_needs_no_yes() {
        let answers = Answers { takes_new: true, ..answers(false, None) };
        assert_eq!(answers.answer(NEW).unwrap(), "SHA256:abc+/9");
        // The rest stays as it is.
        assert!(answers.answer("Password: ").is_err());
    }

    #[test]
    fn a_new_computer_needs_a_yes_to_its_own_key() {
        assert_eq!(answers(false, Some("SHA256:abc+/9")).answer(NEW).unwrap(), "SHA256:abc+/9");
        for trusted in [None, Some("SHA256:abc+/8"), Some("SHA256:abc"), Some("yes")] {
            let unknown = answers(false, trusted).answer(NEW).unwrap_err();
            assert!(
                matches!(unknown, Unknown::Computer { fingerprint, .. } if fingerprint == "SHA256:abc+/9")
            );
        }
    }
}
