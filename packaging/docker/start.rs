//! The first program of the Docker image, which has no shell. It uses only `std`:
//!
//! - `start [OPTION...]` makes the database when there is none, and becomes `honk serve`. The options
//!   go to `honk serve`.
//! - `ready` is the health check: it ends with 0 when `/readyz` answers 200.
//! - With other words, it becomes `honk` with these words, for example `honk demo /data/main.honk`.
//!
//! "Becomes" means `exec`: `honk` keeps the process number 1 and gets the signals of Docker itself.

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

const HONK: &str = "/usr/bin/honk";
const FOLDER: &str = "/data";
const DB: &str = "/data/main.honk";
/// The health check of the image stops after 10 s.
const TIME: Duration = Duration::from_secs(4);

fn main() -> ExitCode {
    let mut words: Vec<OsString> = env::args_os().skip(1).collect();
    let first = words.first().and_then(|word| word.to_str()).unwrap_or_default();
    let result = match first {
        "ready" if words.len() == 1 => ready(),
        "start" => {
            words.remove(0);
            start(&words)
        }
        _ => Err(become_honk(&words)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns only when the program does not start.
fn become_honk(words: &[OsString]) -> io::Error {
    Command::new(HONK).args(words).exec()
}

fn start(options: &[OsString]) -> io::Result<()> {
    if !Path::new(DB).try_exists()? {
        make()?;
    }
    eprintln!(
        "This server has no TLS of its own, so open its port only to your computer: \
         -p 127.0.0.1:7600:7600"
    );
    let words = ["serve", DB, "--listen", "0.0.0.0:7600", "--without-tls"];
    let words: Vec<_> = words.iter().map(OsString::from).chain(options.iter().cloned()).collect();
    Err(become_honk(&words))
}

/// Makes an empty database. `DB` is either complete or not there, also after a crash at any point: the
/// file gets this name only at the end. A link never replaces a file, and each start has a name of its
/// own for the file before that. So of two containers that start with one empty volume, one makes the
/// database, and the other one stops here.
fn make() -> io::Result<()> {
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let new = format!("{FOLDER}/.new-{}", id.trim());
    if !Command::new(HONK).args(["new", &new]).stdout(Stdio::null()).status()?.success() {
        return Err(io::Error::other(format!(
            "no new database in {FOLDER}. The user of the container must be able to write there: use a \
             volume, such as -v honk:{FOLDER}"
        )));
    }
    let linked = fs::hard_link(&new, DB);
    fs::remove_file(&new)?;
    linked.map_err(|error| io::Error::new(error.kind(), format!("{DB}: {error}")))?;
    // Without this, a power cut could remove the name of a file that already has saved records.
    File::open(FOLDER)?.sync_all()?;
    eprintln!("created {DB}");
    Ok(())
}

fn ready() -> io::Result<()> {
    let server = SocketAddr::from((Ipv4Addr::LOCALHOST, 7600));
    let mut stream = TcpStream::connect_timeout(&server, TIME)?;
    stream.set_read_timeout(Some(TIME))?;
    stream.set_write_timeout(Some(TIME))?;
    stream
        .write_all(b"GET /readyz HTTP/1.1\r\nHost: 127.0.0.1:7600\r\nConnection: close\r\n\r\n")?;
    let mut line = [0; 13];
    stream.read_exact(&mut line)?;
    if &line == b"HTTP/1.1 200 " {
        return Ok(());
    }
    Err(io::Error::other("the server is not ready"))
}
