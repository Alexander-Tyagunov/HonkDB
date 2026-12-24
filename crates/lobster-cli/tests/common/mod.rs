//! Starts programs without the settings and the sign-ins of the person who runs the tests.

#![allow(dead_code, reason = "each test uses a part")]

#[cfg(unix)]
pub mod dir;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

pub fn lobster() -> Command {
    command(env!("CARGO_BIN_EXE_lobster"))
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

#[test]
fn a_program_gets_nothing_from_the_person_who_tests() {
    if cfg!(unix) {
        let output = command(find("env")).output().unwrap();
        let names = String::from_utf8(output.stdout).unwrap();
        let names: Vec<_> = names.lines().filter_map(|line| line.split('=').next()).collect();
        assert_eq!(names, ["HOME"]);
    }
}
