//! The connection to `honk app-link`, the program that has the code for SSH and the network.
//!
//! The app and the program talk only through its input and output. Both send frames: a line of JSON, and
//! then as many bytes as its member `bytes` says. A frame of another form ends the connection.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use eframe::egui::Context;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use zeroize::Zeroizing;

use crate::connections::errors::Errors;
use crate::connections::place::is_token;
use crate::connections::text::sentence;
use crate::connections::{Place, Proxy, Secrets, hex, program, shown};

/// The requests that can be on their way at one time. The program refuses more.
const AT_ONE_TIME: usize = 8;
const MOST_LINE: u64 = 1 << 20;
/// The largest answer of a server is a file.
const MOST_BODY: u64 = 64 << 20;
/// How often a request looks if the person still wants it.
const LOOK: Duration = Duration::from_millis(50);

/// Why there is no connection.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub text: String,
    pub unknown: Option<Unknown>,
}

/// What only the person can decide or give.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unknown {
    /// A server with a certificate that nobody proves.
    Server { fingerprint: String, is_changed: bool },
    /// A computer that `ssh` does not know.
    Computer { fingerprint: String, question: String },
    /// A password or a passphrase for `ssh`.
    Secret { question: String },
}

impl From<String> for Refused {
    fn from(text: String) -> Self {
        Self { text, unknown: None }
    }
}

impl From<&'static str> for Refused {
    fn from(text: &'static str) -> Self {
        text.to_owned().into()
    }
}

/// Why a request has no answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Lost {
    pub text: String,
    /// The server can have saved a change, or not.
    pub is_unknown: bool,
}

impl Lost {
    fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), is_unknown: false }
    }
}

impl From<&'static str> for Lost {
    /// After a fault, nobody knows what the server did.
    fn from(text: &'static str) -> Self {
        Self { text: text.into(), is_unknown: true }
    }
}

pub struct Answer {
    pub status: u64,
    /// The rows of an export.
    pub rows: usize,
    pub body: Vec<u8>,
}

/// What the program sends for one request.
enum Part {
    /// The rows of an export that are done.
    Rows(usize),
    End(Result<Answer, Lost>),
}

/// The end of the program that the app sees. When it goes away, the program ends too.
pub struct Link {
    input: Mutex<Option<ChildStdin>>,
    state: Arc<Mutex<State>>,
    /// Tells that a place for a request is free.
    is_free: Condvar,
}

#[derive(Default)]
struct State {
    last: u64,
    /// The requests that have a place.
    running: usize,
    waiting: HashMap<u64, Sender<Part>>,
    /// Why there is no connection any more.
    ended: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A program that connects. A person can stop it.
#[derive(Clone, Default)]
pub struct Connecting(Arc<Mutex<Option<Child>>>);

impl Connecting {
    pub fn stop(&self) {
        if let Some(mut child) = lock(&self.0).take() {
            // Its helper sees the end, and then ends `ssh` and removes the private folder.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The program for this place. The token and the password are never in it.
fn command(
    honk: &Path,
    place: &Place,
    trust: Option<&str>,
    new_user: Option<&str>,
) -> Result<Command, Refused> {
    let mut command = program::quiet(honk);
    command.arg("app-link");
    if !place.is_here() {
        command.arg("--server-port").arg(place.port.to_string());
    }
    if let Some(login) = &place.login {
        command.arg(format!("--login={login}"));
    }
    if let Some(cert) = &place.cert {
        command.arg("--server-cert").arg(cert);
    }
    let (ssh, key, to) = place.way();
    if ssh.is_some() && place.login.is_none() {
        command.arg(format!("--to={to}"));
    }
    if let Some(key) = key {
        command.arg("--ssh-key").arg(key);
    }
    if ssh.is_some() && place.login.is_none() && place.has_settings() {
        command.arg("--ssh-settings");
    }
    let proxy = match place.proxy() {
        Some(Proxy::Google(google)) => Some(google.command()?),
        Some(Proxy::Command(command)) => Some(command.clone()),
        None => None,
    };
    for (name, value) in [
        ("known", place.proof()),
        ("trust", trust),
        ("ssh-proxy", proxy.as_deref()),
        ("add-user", new_user),
    ] {
        if let Some(value) = value {
            command.arg(format!("--{name}={value}"));
        }
    }
    command.arg("--").arg(place.address());
    Ok(command)
}

type Parts = (Child, ChildStdin, ChildStdout, Errors);

fn spawn(mut command: Command, honk: &Path) -> Result<Parts, Refused> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| {
        format!("Cannot start {}: {error}. Install HonkDB again.", honk.display())
    })?;
    let (Some(input), Some(output), Some(errors)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err("The program honk has no input or output.".into());
    };
    Ok((child, input, output, Errors::read(errors)))
}

/// Has the server at the other end of `ssh` add a user to its database, and returns the token. The person said yes to
/// this before.
pub fn add_user(
    honk: &Path,
    place: &Place,
    secrets: &Secrets,
    trust: Option<&str>,
    name: &str,
    connecting: &Connecting,
) -> Result<Zeroizing<String>, Refused> {
    let command = command(honk, place, trust, Some(name))?;
    let (child, input, output, errors) = spawn(command, honk)?;
    *lock(&connecting.0) = Some(child);
    let none = Secrets { token: Zeroizing::default(), ssh: secrets.ssh.clone() };
    let result = greet(input, output, &none);
    let child = lock(&connecting.0).take().ok_or("You stopped the connection.")?;
    let result = result.map_err(|refused| match refused.unknown {
        Some(_) => refused,
        None => errors.add_to(refused.text).into(),
    });
    end(child);
    match result?.2 {
        Some(token) if is_token(&token) => Ok(token.into()),
        _ => Err("The server gave no token.".into()),
    }
}

impl Link {
    /// Connects. `honk` has a full path.
    pub fn start(
        ctx: &Context,
        honk: &Path,
        place: &Place,
        secrets: &Secrets,
        trust: Option<&str>,
        connecting: &Connecting,
    ) -> Result<(Self, Option<String>), Refused> {
        if secrets.token.is_empty() {
            return Err("This is not a token of honk serve.".into());
        }
        let command = command(honk, place, trust, None)?;
        let (child, input, output, errors) = spawn(command, honk)?;
        *lock(&connecting.0) = Some(child);
        let result = greet(input, output, secrets).map_err(|refused| match refused.unknown {
            // The question says it all.
            Some(_) => refused,
            None => errors.add_to(refused.text).into(),
        });
        let child = lock(&connecting.0).take().ok_or("You stopped the connection.")?;
        let (input, mut output, proof) = match result {
            Ok(parts) => parts,
            Err(error) => {
                end(child);
                return Err(error);
            }
        };
        let state = Arc::new(Mutex::new(State::default()));
        let (shared, ctx) = (Arc::clone(&state), ctx.clone());
        thread::spawn(move || {
            let reason = loop {
                match read_frame(&mut output) {
                    Ok(Some((head, body))) => {
                        if let Some(reason) = deliver(&shared, &head, body) {
                            break reason;
                        }
                    }
                    Ok(None) => break "The connection ended.".to_owned(),
                    Err(error) => {
                        break format!("The program honk sent a wrong answer: {error}");
                    }
                }
            };
            end(child);
            let reason = errors.add_to(reason);
            let mut state = lock(&shared);
            state.ended = Some(reason);
            // Each request sees the end of its sender.
            state.waiting.clear();
            drop(state);
            ctx.request_repaint();
        });
        Ok((Self { input: Mutex::new(Some(input)), state, is_free: Condvar::new() }, proof))
    }

    /// Why the connection ended, when it did.
    pub fn ended(&self) -> Option<String> {
        lock(&self.state).ended.clone()
    }

    /// Sends a request and waits for its answer. `goes_on` gets the rows of an export that are done, and
    /// ends the request with `false`.
    pub fn ask(
        &self,
        call: &Json,
        body: &[u8],
        mut goes_on: impl FnMut(Option<usize>) -> bool,
    ) -> Result<Answer, Lost> {
        let (sender, parts) = mpsc::channel();
        let mut state = lock(&self.state);
        while state.running == AT_ONE_TIME && state.ended.is_none() {
            let wait = self.is_free.wait_timeout(state, LOOK);
            state = wait.unwrap_or_else(PoisonError::into_inner).0;
            if !goes_on(None) {
                return Err(Lost::new(STOPPED));
            }
        }
        if let Some(reason) = &state.ended {
            return Err(Lost::new(reason));
        }
        state.last += 1;
        state.running += 1;
        let n = state.last;
        state.waiting.insert(n, sender);
        drop(state);
        let head = json!({ "n": n, "call": call, "bytes": body.len() });
        let is_sent = self.send(&head, body).is_ok();
        let result = loop {
            match parts.recv_timeout(LOOK) {
                Ok(Part::End(result)) => break result,
                Ok(Part::Rows(rows)) if goes_on(Some(rows)) => {}
                Err(RecvTimeoutError::Timeout) if goes_on(None) => {}
                Ok(Part::Rows(_)) | Err(RecvTimeoutError::Timeout) => {
                    let _ = self.send(&json!({ "n": n, "call": "stop" }), b"");
                    break Err(Lost::new(STOPPED));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let text = self.ended().unwrap_or_else(|| "The connection ended.".into());
                    // A part of a change can be on its way already.
                    break Err(Lost { text, is_unknown: is_sent });
                }
            }
        };
        let mut state = lock(&self.state);
        state.waiting.remove(&n);
        state.running -= 1;
        drop(state);
        self.is_free.notify_one();
        result
    }

    fn send(&self, head: &Json, body: &[u8]) -> io::Result<()> {
        let mut input = lock(&self.input);
        let input = input.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        writeln!(input, "{head}")?;
        input.write_all(body)?;
        input.flush()
    }
}

const STOPPED: &str = "You stopped this work.";

/// The last part is the SHA-256 of the certificate of the server, or the token of [`add_user`].
type Ready = (ChildStdin, BufReader<ChildStdout>, Option<String>);

/// The first frames, until the program is connected and knows the token.
fn greet(mut input: ChildStdin, output: ChildStdout, secrets: &Secrets) -> Result<Ready, Refused> {
    let mut output = BufReader::new(output);
    let version = env!("CARGO_PKG_VERSION");
    let mut is_known = false;
    loop {
        let (head, _) = match read_frame(&mut output) {
            Ok(Some(frame)) => frame,
            Ok(None) => return Err("There is no connection.".into()),
            Err(error) => {
                return Err(format!("The program honk gave a wrong answer: {error}").into());
            }
        };
        if let Some(text) = head["ended"].as_str() {
            let unknown = Unknown::deserialize(&head["unknown"]).ok();
            return Err(Refused { text: sentence(text), unknown });
        }
        if head["version"] == version {
            is_known = true;
            let token = &secrets.token;
            // The characters of a token need no escape. No error here shows it.
            if !token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err("This is not a token of honk serve.".into());
            }
            // The text has its full size from the start, because one that grows leaves copies.
            let secret = hex(secrets.ssh.as_bytes());
            let mut line = Zeroizing::new(String::with_capacity(token.len() + secret.len() + 32));
            for part in ["{\"token\":\"", token, "\",\"secret\":\"", &secret, "\"}\n"] {
                line.push_str(part);
            }
            // The next frame says what is wrong.
            let _ = input.write_all(line.as_bytes()).and_then(|()| input.flush());
        } else if !is_known {
            return Err(format!(
                "The program honk next to this app has another version than {version}. Install \
                 HonkDB again."
            )
            .into());
        } else if let (true, Some(token)) = (secrets.token.is_empty(), head["token"].as_str()) {
            return Ok((input, output, Some(token.to_owned())));
        } else if head["ready"].is_object() {
            return Ok((input, output, head["known"].as_str().map(str::to_owned)));
        } else {
            return Err("The program honk gave an answer that this app does not know.".into());
        }
    }
}

/// `None` is the end of the output.
fn read_frame(output: &mut impl BufRead) -> io::Result<Option<(Json, Vec<u8>)>> {
    let wrong = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text);
    let mut line = Vec::new();
    if output.by_ref().take(MOST_LINE).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    let head: Json = serde_json::from_slice(&line).map_err(|_| wrong("it is not JSON"))?;
    let size = head["bytes"].as_u64().filter(|size| *size <= MOST_BODY);
    let size = size.ok_or_else(|| wrong("it has a wrong length"))?;
    let mut body = Vec::new();
    if output.by_ref().take(size).read_to_end(&mut body)? as u64 != size {
        return Err(wrong("it is not complete"));
    }
    Ok(Some((head, body)))
}

/// Gives a frame to its request. Returns the reason when it is the last one.
fn deliver(state: &Mutex<State>, head: &Json, body: Vec<u8>) -> Option<String> {
    if let Some(text) = head["ended"].as_str() {
        return Some(sentence(text));
    }
    let rows = head["rows"].as_u64().unwrap_or_default() as usize;
    let part = if let Some(text) = head["error"].as_str() {
        // Without the member, nobody knows.
        let is_unknown = head["is_unknown"] != false;
        Part::End(Err(Lost { text: shown(text), is_unknown }))
    } else if let Some(status) = head["status"].as_u64() {
        Part::End(Ok(Answer { status, rows, body }))
    } else if rows > 0 {
        Part::Rows(rows)
    } else {
        return Some("The program honk gave an answer that this app does not know.".into());
    };
    // A request that the person stopped does not wait any more.
    if let Some(sender) = head["n"].as_u64().and_then(|n| lock(state).waiting.get(&n).cloned()) {
        let _ = sender.send(part);
    }
    None
}

/// Waits for the program, so that no process stays in the list of the system.
fn end(mut child: Child) {
    drop(child.stdin.take());
    let _ = child.kill();
    let _ = child.wait();
}

/// Stops a request when `stop` is `true`. It is one independent value, so the order of other memory does
/// not matter.
pub fn until(stop: Option<&AtomicBool>) -> impl FnMut(Option<usize>) -> bool + '_ {
    move |_| !stop.is_some_and(|stop| stop.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_frame_of_another_form_is_an_error() {
        let mut good =
            &b"{\"n\":1,\"status\":200,\"bytes\":2}\nab{\"ended\":\"x\",\"bytes\":0}\n"[..];
        assert_eq!(read_frame(&mut good).unwrap().unwrap().1, b"ab");
        assert_eq!(read_frame(&mut good).unwrap().unwrap().0["ended"], "x");
        assert!(read_frame(&mut good).unwrap().is_none());
        let long = format!("{{\"a\":\"{}\"}}", "a".repeat(MOST_LINE as usize));
        for wrong in
            ["x\n", "{}\n", "{\"bytes\":-1}\n", "{\"bytes\":99999999999}\n", "{\"bytes\":3}\nab"]
                .into_iter()
                .chain([long.as_str()])
        {
            assert!(
                read_frame(&mut wrong.as_bytes()).is_err(),
                "{}",
                &wrong[..wrong.len().min(40)]
            );
        }
    }

    #[test]
    fn a_text_of_another_computer_cannot_hide_a_part() {
        assert_eq!(sentence("the key\u{1b}[2J\u{202e}x"), "The key\\u{1b}[2J\\u{202e}x.");
    }
}
