//! Runs a command at a terminal, and types an answer to each question.

#![allow(dead_code, reason = "each test uses a part")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Output, Stdio};
use std::thread;

use rustix::fs::OFlags;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

pub const RING: &str = "marker of the ring 1";

/// Answers each question that ends with `: ` with the next text. A question without an answer fails.
/// The answer to `[y/N]` is no. The shell gets one of `lines` at each prompt, because it does not keep
/// what somebody typed before.
pub fn typed(mut command: Command, answers: &[&str], lines: &str) -> Output {
    let keyboard = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&keyboard).unwrap();
    unlockpt(&keyboard).unwrap();
    let name = ptsname(&keyboard, Vec::new()).unwrap();
    let mut options = OpenOptions::new();
    options.read(true).write(true).custom_flags(OFlags::NOCTTY.bits().cast_signed());
    let screen = options.open(OsStr::from_bytes(name.as_bytes())).unwrap();
    let mut keyboard = File::from(keyboard);
    let mut shown = keyboard.try_clone().unwrap();
    // What the program writes to the terminal. Without a reader, macOS lets the program wait.
    thread::spawn(move || io::copy(&mut shown, &mut io::sink()));
    command.stdin(screen).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    drop(command);
    let mut errors = child.stderr.take().unwrap();
    let (mut output, mut no) = (child.stdout.take().unwrap(), keyboard.try_clone().unwrap());
    let mut lines = lines.lines().map(str::to_owned).collect::<Vec<_>>().into_iter();
    let said = thread::spawn(move || {
        let (mut said, mut byte) = (Vec::new(), [0]);
        while let Ok(1) = output.read(&mut byte) {
            said.push(byte[0]);
            if said.ends_with(b"[y/N] ") {
                writeln!(no, "n").unwrap();
            }
            // The start of each prompt.
            if said.ends_with(b"\x1b[?2004h")
                && let Some(line) = lines.next()
            {
                writeln!(no, "{line}").unwrap();
            }
        }
        said
    });
    let (mut shown, mut byte, mut answers) = (Vec::new(), [0], answers.iter());
    while let Ok(1) = errors.read(&mut byte) {
        shown.push(byte[0]);
        let line = shown.rsplit(|byte| *byte == b'\n').next().unwrap();
        let is_question =
            [&b"assword of your key ring: "[..], b"Password: ", b"password again: ", b"admin: "]
                .iter()
                .any(|end| line.ends_with(end));
        if is_question {
            let Some(answer) = answers.next() else {
                let _ = child.kill();
                panic!("nobody answers: {}", String::from_utf8_lossy(&shown));
            };
            writeln!(keyboard, "{answer}").unwrap();
        }
    }
    let status = child.wait().unwrap();
    Output { status, stdout: said.join().unwrap(), stderr: shown }
}
