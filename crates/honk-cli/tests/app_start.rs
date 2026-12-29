//! The desktop app starts `honk` with a pipe at its input, its output and its errors, on each system.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// On a real Windows computer, `honk` refused these pipes, and no cloud database opened. Wine did not show this.
#[test]
fn the_app_can_start_its_two_helpers() {
    for words in [&["app-ring"][..], &["app-link", "--", "tcp://127.0.0.1"]] {
        let mut honk = Command::new(env!("CARGO_BIN_EXE_honk"));
        honk.args(words).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut honk, 0x0000_0008);
        let mut child = honk.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        // The end of its input ends it.
        let output = child.wait_with_output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        let version = format!("\"version\":\"{}\"", env!("CARGO_PKG_VERSION"));
        assert!(line.contains(&version), "{words:?} said {line:?} and {errors:?}");
    }
}
