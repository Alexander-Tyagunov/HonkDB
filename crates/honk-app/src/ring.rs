//! The key ring of the person, which `honk app-ring` opens.
//!
//! The app has no code for the key ring. The program next to it lists its databases, takes the password one
//! time and then gives the token of each database that the person opens. It ends with the app. Its texts are
//! lines of JSON, see `honk-cli/src/ring/for_app.rs`.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::cloud::{Place, sentence};

/// The longest password that a key ring takes, in bytes.
pub const LONGEST_PASSWORD: usize = 256;
const MOST_LINE: usize = 1 << 20;
const WRONG: &str =
    "The program honk gave an answer that this app does not know. Install HonkDB again.";

/// A text that grows would leave copies of its parts in the memory.
pub fn empty_password() -> Zeroizing<String> {
    Zeroizing::new(String::with_capacity(4 * LONGEST_PASSWORD))
}

/// All copies are the same one.
#[derive(Clone, Default)]
pub struct Ring(Arc<Mutex<Option<Program>>>);

struct Program {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub enum Opened {
    Token(Zeroizing<String>),
    /// It needs the password.
    Locked,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Task<'t> {
    List,
    Open { address: String, port: Option<u16>, name: &'t str, password: Option<&'t str> },
}

#[derive(Deserialize)]
struct Answer {
    version: Option<String>,
    servers: Option<Vec<Server>>,
    token: Option<String>,
    #[serde(default)]
    locked: bool,
    wrong: Option<String>,
}

#[derive(Deserialize)]
struct Server {
    address: String,
    port: Option<u16>,
    name: String,
}

impl Ring {
    /// The databases that this computer joined.
    pub fn list(&self, honk: &Path) -> Result<Vec<Place>, String> {
        // Such an address works only on macOS and Linux.
        if !cfg!(unix) {
            return Ok(Vec::new());
        }
        let servers = self.ask(honk, &Task::List)?.servers.ok_or(WRONG)?;
        Ok(servers.into_iter().map(place).collect())
    }

    /// The token of one database. The password is necessary one time.
    pub fn open(
        &self,
        honk: &Path,
        place: &Place,
        password: Option<&Zeroizing<String>>,
    ) -> Result<Opened, String> {
        let task = Task::Open {
            address: place.address(),
            port: (!place.is_here()).then_some(place.port),
            name: place.login.as_deref().unwrap_or_default(),
            password: password.map(|text| text.as_str()),
        };
        match self.ask(honk, &task)? {
            Answer { token: Some(token), .. } => Ok(Opened::Token(Zeroizing::new(token))),
            Answer { locked: true, .. } => Ok(Opened::Locked),
            _ => Err(WRONG.into()),
        }
    }

    /// One request at a time. After an error of the program, the next one starts it again, and it is locked.
    fn ask(&self, honk: &Path, task: &Task<'_>) -> Result<Answer, String> {
        let mut program = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if program.is_none() {
            *program = Some(Program::start(honk)?);
        }
        let result = program.as_mut().ok_or(WRONG)?.ask(task);
        match result {
            Ok(Answer { wrong: Some(text), .. }) => Err(sentence(&text)),
            Ok(answer) => Ok(answer),
            Err(_) => {
                *program = None;
                Err("The program for the key ring ended. Try again.".into())
            }
        }
    }
}

impl Program {
    /// `honk` has a full path.
    fn start(honk: &Path) -> Result<Self, String> {
        let mut command = Command::new(honk);
        command.arg("app-ring").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(|error| {
            format!("Cannot start {}: {error}. Install HonkDB again.", honk.display())
        })?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(WRONG.into());
        };
        let mut program = Self { child, input, output };
        let first = program.read().map_err(|_| WRONG)?;
        if first.version.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
            return Err(WRONG.into());
        }
        Ok(program)
    }

    fn ask(&mut self, task: &Task<'_>) -> io::Result<Answer> {
        // Its full size from the start, also when each byte of the password needs an escape.
        let mut line = Zeroizing::new(Vec::with_capacity(16 << 10));
        serde_json::to_writer(&mut *line, task)?;
        line.push(b'\n');
        self.input.write_all(&line)?;
        self.read()
    }

    /// Without a buffer that would keep a token.
    fn read(&mut self) -> io::Result<Answer> {
        let mut line = Zeroizing::new(Vec::with_capacity(16 << 10));
        let mut byte = [0];
        while byte != *b"\n" {
            if line.len() == MOST_LINE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.output.read_exact(&mut byte)?;
            line.push(byte[0]);
        }
        Ok(serde_json::from_slice(&line)?)
    }
}

fn place(Server { address, port, name }: Server) -> Place {
    let host = address.strip_prefix("ssh://").map(str::to_owned).unwrap_or(address);
    // A server on this computer has its port in the address.
    Place { host, port: port.unwrap_or(7600), cert: None, login: Some(name) }
}
