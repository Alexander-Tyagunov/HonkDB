//! The login keychain. The program `security` of macOS reads and writes it. An entry thus belongs to this program and
//! not to one version of the app, so macOS does not ask again after each update.
//!
//! A secret goes only through the input and the output of the program, because each user can see arguments.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use zeroize::Zeroizing;

use super::SERVICE;

const PROGRAM: &str = "/usr/bin/security";
/// `errSecItemNotFound`, as the end of this program.
const NOT_FOUND: i32 = 44;
/// The program reads a line of at most 4096 bytes.
const MOST_LINE: usize = 4000;

pub fn read(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    let mut command = Command::new(PROGRAM);
    command.args(["find-generic-password", "-s", SERVICE, "-a", id, "-w"]);
    let mut output = command.stdin(Stdio::null()).output().map_err(|error| error.to_string())?;
    let text = Zeroizing::new(std::mem::take(&mut output.stdout));
    if output.status.code() == Some(NOT_FOUND) {
        return Ok(None);
    }
    check(&output)?;
    Ok(std::str::from_utf8(&text).ok().map(|text| Zeroizing::new(text.trim().to_owned())))
}

pub fn save(id: &str, text: &str) -> Result<(), String> {
    let id_text = quoted(id);
    let mut line = Zeroizing::new(String::with_capacity(MOST_LINE + 1));
    for part in ["add-generic-password -U -s ", SERVICE, " -a ", &id_text, " -w ", text, "\n"] {
        line.push_str(part);
    }
    if line.len() > MOST_LINE {
        return Err("it is too long".into());
    }
    let mut command = Command::new(PROGRAM);
    command.arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut run = || {
        let mut child = command.spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(line.as_bytes())?;
        }
        child.wait_with_output()
    };
    let output = run().map_err(|error| error.to_string())?;
    // The program can end without an error after a line that did nothing.
    if read(id)?.is_some_and(|saved| *saved == text) {
        return Ok(());
    }
    check(&output)?;
    Err(said(&output).unwrap_or_else(|| "the keychain did not take it".into()))
}

pub fn remove(id: &str) -> Result<(), String> {
    let mut command = Command::new(PROGRAM);
    command.args(["delete-generic-password", "-s", SERVICE, "-a", id]);
    let output = command.stdin(Stdio::null()).output().map_err(|error| error.to_string())?;
    if output.status.code() == Some(NOT_FOUND) { Ok(()) } else { check(&output) }
}

/// One word for the program.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn check(output: &Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    Err(said(output).unwrap_or_else(|| format!("the keychain ended with {}", output.status)))
}

fn said(output: &Output) -> Option<String> {
    let text = String::from_utf8_lossy(&output.stderr);
    let text = text.trim().trim_end_matches('.');
    (!text.is_empty()).then(|| crate::cloud::shown(text))
}
