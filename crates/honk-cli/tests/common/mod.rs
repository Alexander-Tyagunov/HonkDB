//! Starts programs without the settings and the sign-ins of the person who runs the tests.

#![allow(dead_code, reason = "each test uses a part")]

#[cfg(unix)]
pub mod dir;
#[cfg(unix)]
pub mod secure;
#[cfg(unix)]
pub mod shop;
#[cfg(unix)]
pub mod typed;

#[path = "../../../test_dir.rs"]
mod test_dir;

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub use test_dir::TestDir;

/// An empty folder for one test, in the folder of the build. It goes away at the end of the test.
pub fn directory(name: &str) -> TestDir {
    TestDir::at(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name))
}

/// A running program. It stops also when the test fails, so it holds no removed files.
pub struct Server(pub Child);

impl Deref for Server {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Server {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The environment is empty, except for an empty home directory.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("home");
    fs::create_dir_all(&home).unwrap();
    let mut command = Command::new(program);
    command.env_clear().env("HOME", home);
    // Windows opens no socket without it.
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
}

pub fn honk() -> Command {
    command(env!("CARGO_BIN_EXE_honk"))
}

/// Sends JSON to a server. Returns the status of the answer.
pub fn post(address: &str, token: &str, path: &str, body: &str) -> u16 {
    let mut stream = TcpStream::connect(address).unwrap();
    let length = body.len();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {length}\r\n\r\n{body}"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.split(' ').nth(1).unwrap().parse().unwrap()
}

/// Runs a script that finds only these programs.
#[cfg(unix)]
pub fn script(path: &Path, tools: &[&str], bin: &Path) -> Command {
    fs::create_dir_all(bin).unwrap();
    for tool in tools {
        let link = bin.join(tool);
        if !link.exists() {
            std::os::unix::fs::symlink(find(tool), link).unwrap();
        }
    }
    let mut command = command("/bin/sh");
    command.arg(path).env("PATH", bin);
    command
}

/// A program of the system. The `PATH` of the person can have another one with the same name.
pub fn find(tool: &str) -> PathBuf {
    let places = ["/usr/bin", "/bin"].map(|dir| Path::new(dir).join(tool));
    places.into_iter().find(|path| path.exists()).unwrap_or_else(|| panic!("there is no {tool}"))
}

/// The memory of a program in KiB. Only Linux knows the most memory until now, `VmHWM`. Others give
/// the memory of now.
pub fn memory(id: u32, kind: &str) -> usize {
    // A small Linux image has no `ps`.
    if let Ok(status) = fs::read_to_string(format!("/proc/{id}/status")) {
        let line = status.lines().find(|line| line.starts_with(kind)).unwrap();
        return line.split_whitespace().nth(1).unwrap().parse().unwrap();
    }
    let output = command(find("ps")).args(["-o", "rss=", "-p", &id.to_string()]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().parse().unwrap()
}

#[test]
fn a_program_gets_nothing_from_the_person_who_tests() {
    if cfg!(unix) {
        let output = command(find("env")).output().unwrap();
        let names = String::from_utf8(output.stdout).unwrap();
        let names: Vec<_> = names.lines().filter_map(|line| line.split('=').next()).collect();
        assert_eq!(names, ["HOME"]);
    }
}
