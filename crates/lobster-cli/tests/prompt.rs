//! Types a password for `lobster web-account add` at a terminal.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::OFlags;
use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, tcgetattr};

const PASSWORD: &str = "marker password 1";

/// A terminal and the program that reads from it.
struct Terminal {
    keyboard: File,
    screen: File,
    /// What the program writes to the terminal. Without a reader, macOS lets the program wait.
    shown: Arc<Mutex<Vec<u8>>>,
    child: Child,
    errors: BufReader<ChildStderr>,
}

impl Terminal {
    fn start(db: &Path) -> Self {
        let keyboard = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&keyboard).unwrap();
        unlockpt(&keyboard).unwrap();
        let name = ptsname(&keyboard, Vec::new()).unwrap();
        let mut options = OpenOptions::new();
        options.read(true).write(true).custom_flags(OFlags::NOCTTY.bits().cast_signed());
        let screen = options.open(OsStr::from_bytes(name.as_bytes())).unwrap();
        let mut command = common::lobster();
        command.arg("web-account").arg("add").arg(db).arg("anna");
        command.stdin(screen.try_clone().unwrap()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let errors = BufReader::new(child.stderr.take().unwrap());
        let keyboard = File::from(keyboard);
        let (mut output, shown) = (keyboard.try_clone().unwrap(), Arc::<Mutex<Vec<u8>>>::default());
        let all = Arc::clone(&shown);
        thread::spawn(move || {
            let mut part = [0; 256];
            while let Ok(size @ 1..) = output.read(&mut part) {
                all.lock().unwrap().extend_from_slice(&part[..size]);
            }
        });
        let mut terminal = Self { keyboard, screen, shown, child, errors };
        assert_eq!(terminal.read_to(':'), "Password:");
        terminal
    }

    fn read_to(&mut self, end: char) -> String {
        let mut text = Vec::new();
        self.errors.read_until(end as u8, &mut text).unwrap();
        String::from_utf8(text).unwrap()
    }

    fn shows_typed_text(&self) -> bool {
        tcgetattr(&self.screen).unwrap().local_modes.contains(LocalModes::ECHO)
    }

    fn send(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.child), signal).unwrap();
    }

    /// Waits for the end of the program, but not without a limit.
    fn end(&mut self) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "the program does not end");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn new_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let made = common::lobster().arg("new").arg(dir.join("a")).status();
    assert!(made.unwrap().success());
    dir
}

/// WEB-06: a signal in the middle of a password.
#[test]
fn a_signal_gives_back_the_usual_terminal_and_makes_no_account() {
    let dir = new_dir("prompt-signal");
    for signal in [Signal::INT, Signal::TERM, Signal::QUIT, Signal::HUP] {
        let mut terminal = Terminal::start(&dir.join("a"));
        assert!(!terminal.shows_typed_text(), "{signal:?}");
        terminal.keyboard.write_all(b"half of a marker").unwrap();
        terminal.send(signal);
        assert_eq!(terminal.end().code(), Some(1), "{signal:?}");
        assert!(terminal.shows_typed_text(), "{signal:?}");
        let mut rest = String::new();
        terminal.errors.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("nothing changed") && !rest.contains("marker"), "{rest}");
        for file in ["a.web-accounts", "a.tokens"] {
            assert!(!dir.join(file).exists(), "{signal:?} {file}");
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// WEB-06: Ctrl-Z would leave the shell with a terminal that shows no typed text.
#[test]
fn a_pause_does_nothing_and_the_password_is_never_visible() {
    let dir = new_dir("prompt-pause");
    let mut terminal = Terminal::start(&dir.join("a"));
    terminal.send(Signal::TSTP);
    thread::sleep(Duration::from_millis(200));
    assert!(!terminal.shows_typed_text());
    for i in 0..2 {
        writeln!(terminal.keyboard, "{PASSWORD}").unwrap();
        if i == 0 {
            assert!(terminal.read_to(':').ends_with("again:"));
        }
    }
    assert!(terminal.end().success());
    assert!(terminal.shows_typed_text());
    let shown = terminal.shown.lock().unwrap().clone();
    assert!(!String::from_utf8_lossy(&shown).contains("marker"), "the screen shows it");
    assert!(fs::read_to_string(dir.join("a.web-accounts")).unwrap().contains("\"anna\""));
    fs::remove_dir_all(&dir).unwrap();
}
