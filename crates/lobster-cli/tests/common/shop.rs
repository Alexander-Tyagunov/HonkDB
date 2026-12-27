//! `ssh://HOST` with a program that stands for `ssh`. It writes its arguments to a file and waits, and the
//! test carries the bytes between its socket and the server. So no test needs an SSH server.

#![allow(dead_code, reason = "each test uses a part")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, test_kill_process};

use super::dir::Dir;

pub const HOST: &str = "ssh://anna@db.example.com:2222";
/// Like the real one, it does not know each option of its command line, and it runs until a signal.
pub const SSH: &str = r#"#!/bin/sh
case "$*" in *-V*) exit 0 ;; esac
for word in "$@"; do printf '%s\n' "$word"; done >"$HERE/words.new"
echo $$ >"$HERE/pid"
echo "$SSH_ASKPASS_REQUIRE$SSH_ASKPASS" >"$HERE/asks"
/bin/mv "$HERE/words.new" "$HERE/words"
exec /bin/sleep 60
"#;

/// A folder with a database, its server, its tokens and the other `ssh`.
pub struct Shop {
    pub dir: Dir,
    server: Option<Child>,
    pub address: String,
    /// A false server closes the connection without an answer.
    pub is_silent: Arc<AtomicBool>,
}

impl Drop for Shop {
    fn drop(&mut self) {
        if let Some(server) = &mut self.server {
            let _ = server.kill();
            let _ = server.wait();
        }
    }
}

impl Shop {
    pub fn new(name: &str, more: &[&str]) -> Self {
        let mut shop = Self::with_orders(name);
        shop.serve(more);
        shop
    }

    /// With the database `db`, and without a server.
    pub fn with_orders(name: &str) -> Self {
        let shop = Self::empty(name);
        fs::write(shop.dir.join("a.csv"), "name,total\nBo,1.50\nCy,12345678901.25\n\"D,e\",\n")
            .unwrap();
        shop.finish(&["new", "db"]);
        shop.finish(&["import", "db", "a.csv", "--into", "orders"]);
        shop
    }

    pub fn finish(&self, args: &[&str]) -> Vec<u8> {
        let output = super::lobster().current_dir(&*self.dir).args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    }

    /// Makes a token for each role and starts the server of the database `db`.
    pub fn serve(&mut self, more: &[&str]) {
        for (role, notes) in [("read", "use"), ("write", "add"), ("admin", "none")] {
            private(
                &self.dir.join(role),
                &self.finish(&["user", "add", "db", role, "--role", role, "--knowledge", notes]),
            );
        }
        let mut server = super::lobster();
        server.current_dir(&*self.dir).args(["serve", "db", "--listen", "127.0.0.1:0"]).args(more);
        let mut server = server.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        self.dir.guard(&server);
        let mut line = String::new();
        let mut log = BufReader::new(server.stderr.take().unwrap());
        log.read_line(&mut line).unwrap();
        thread::spawn(move || io::copy(&mut log, &mut io::sink()));
        self.server = Some(server);
        self.address = line.split("://").nth(1).expect(&line).split('"').next().unwrap().into();
    }

    /// Without a database, for a false server.
    pub fn empty(name: &str) -> Self {
        // The path of a socket must be short. On a Mac, the temporary folder of the system is too long.
        let dir = Dir::new(Path::new("/tmp").join(format!("lr-{name}-{}", std::process::id())));
        for folder in ["bin", "tmp"] {
            fs::create_dir(dir.join(folder)).unwrap();
        }
        program(&dir.join("bin/ssh"), SSH);
        private(&dir.join("read"), b"marker_token\n");
        Self { dir, server: None, address: String::new(), is_silent: Arc::default() }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let _ = fs::remove_file(self.dir.join("words"));
        let mut command = super::lobster();
        command.current_dir(&*self.dir).env("HERE", &*self.dir).env("TMPDIR", self.dir.join("tmp"));
        // For the key ring.
        command.env("HOME", &*self.dir);
        command.env("PATH", self.dir.join("bin")).env("SSH_ASKPASS", "/bin/false");
        command.args(args).stdin(Stdio::null());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    /// What `ssh` does: the socket of its option -L leads to the server.
    pub fn carry(&self, child: &Child) {
        self.dir.guard(child);
        self.connect();
    }

    /// The same for a program that another one started.
    pub fn connect(&self) {
        let words = self.words();
        let at = words.iter().position(|word| word == "-L").unwrap();
        let (socket, place) = words[at + 1].split_once(':').unwrap();
        assert_eq!(place, "127.0.0.1:7600");
        let (listener, to) = (UnixListener::bind(socket).unwrap(), self.address.clone());
        thread::spawn(move || {
            for client in listener.incoming().map_while(Result::ok) {
                let to = to.clone();
                thread::spawn(move || carry(client, TcpStream::connect(to).unwrap()));
            }
        });
    }

    pub fn start(&self, args: &[&str]) -> Child {
        let child = self.command(args).spawn().unwrap();
        self.carry(&child);
        child
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.start(args).wait_with_output().unwrap()
    }

    pub fn words(&self) -> Vec<String> {
        until("ssh", || self.dir.join("words").exists());
        fs::read_to_string(self.dir.join("words")).unwrap().lines().map(str::to_owned).collect()
    }

    pub fn server(&self) -> Pid {
        Pid::from_child(self.server.as_ref().unwrap())
    }

    pub fn ssh(&self) -> Pid {
        let id = fs::read_to_string(self.dir.join("pid")).unwrap().trim().parse().unwrap();
        Pid::from_raw(id).unwrap()
    }

    /// The private folders of the commands.
    pub fn folders(&self) -> Vec<PathBuf> {
        fs::read_dir(self.dir.join("tmp")).unwrap().map(|entry| entry.unwrap().path()).collect()
    }

    pub fn is_clean(&self) {
        until("the end of ssh", || test_kill_process(self.ssh()).is_err());
        until("the end of the folder", || self.folders().is_empty());
    }
}

pub fn carry(client: UnixStream, server: TcpStream) {
    let (mut from, mut to) = (client.try_clone().unwrap(), server.try_clone().unwrap());
    let there = thread::spawn(move || {
        let _ = io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    let (mut from, mut to) = (server, client);
    let _ = io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Both);
    there.join().unwrap();
}

pub fn until(what: &str, is_so: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

pub fn private(path: &Path, text: &[u8]) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

pub fn program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Answers each request with the same bytes, and counts the requests. With 0 times, they come once and the answer does not end.
pub fn false_server(
    shop: &mut Shop,
    head: &'static str,
    body: &'static [u8],
    times: usize,
) -> Arc<AtomicUsize> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    shop.address = listener.local_addr().unwrap().to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let (counted, is_silent) = (Arc::clone(&count), Arc::clone(&shop.is_silent));
    thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().map_while(Result::ok) {
            let (mut check, mut length, mut is_schema) = (String::new(), 0, false);
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                is_schema |= line.contains("/v1/schema");
                let (name, value) = line.trim().split_once(": ").unwrap_or_default();
                match name {
                    "Lobster-Request-Check" => value.clone_into(&mut check),
                    "Content-Length" => length = value.parse().unwrap(),
                    _ => {}
                }
            }
            let _ = reader.read_exact(&mut vec![0; length]);
            if !is_schema {
                counted.fetch_add(1, Ordering::SeqCst);
            }
            if is_silent.load(Ordering::SeqCst) {
                continue;
            }
            // An export asks for it first.
            let schema = &br#"{"zone":"UTC"}"#[..];
            let (head, body, times) = if is_schema {
                ("HTTP/1.1 200 OK\r\nContent-Length: 14", schema, 1)
            } else {
                (head, body, times)
            };
            let head = format!(
                "{head}\r\nLobster-Api-Version: 1\r\nLobster-Request-Check: {check}\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            for _ in 0..times.max(1) {
                if stream.write_all(body).is_err() {
                    break;
                }
            }
            if times == 0 {
                held.push(stream);
            }
        }
    });
    count
}
