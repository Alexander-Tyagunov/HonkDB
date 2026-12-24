//! Runs `lobster web` and `lobster serve` as programs, with TLS or a Unix socket between them.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const PASSWORD: &str = "marker password 1";

/// A program that stops at the end of the test, also after a failure.
struct Running {
    child: Child,
    address: String,
    /// What a browser sends as the host.
    host: String,
    log: Option<JoinHandle<String>>,
}

impl Running {
    fn start(args: &[&str]) -> Self {
        Self::start_in(Path::new("."), args)
    }

    fn start_in(dir: &Path, args: &[&str]) -> Self {
        let mut command = common::lobster();
        let mut child = command
            .current_dir(dir)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut log = BufReader::new(child.stderr.take().unwrap());
        let mut first = String::new();
        log.read_line(&mut first).unwrap();
        let address: String = first
            .split("://")
            .nth(1)
            .or(first.split("unix:").nth(1))
            .expect(&first)
            .split('"')
            .next()
            .unwrap()
            .into();
        let mut host = address.clone();
        if args[0] == "web" {
            let mut line = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
            host = line.trim().split("http://").nth(1).unwrap().trim_end_matches('/').to_owned();
        }
        let log = thread::spawn(move || {
            let mut text = String::new();
            log.read_to_string(&mut text).unwrap();
            text
        });
        Self { child, address, host, log: Some(log) }
    }

    fn stop(mut self) -> String {
        self.child.kill().unwrap();
        self.log.take().unwrap().join().unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lobster(args: &[&str], input: &str) -> Output {
    let mut command = common::lobster();
    let command = command.args(args).stdin(Stdio::piped());
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn request(host: &str, path: &str, head: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
         Connection: close\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\
         {head}\r\n{body}"
    )
}

fn post(server: &Running, path: &str, head: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(&server.address).unwrap();
    stream.write_all(request(&server.host, path, head, body).as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// Makes a directory with a database, a certificate and its private part.
fn shop(name: &str) -> (PathBuf, [String; 3]) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let [db, cert, private] = ["shop.lobster", "server-cert", "server-private"]
        .map(|name| dir.join(name).to_str().unwrap().to_owned());
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    for (path, text) in [(&cert, made.cert.pem()), (&private, made.signing_key.serialize_pem())] {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    (dir, [db, cert, private])
}

/// Starts `lobster serve` with TLS at a free port.
fn serve([db, cert, private]: &[String; 3]) -> Running {
    let free = "127.0.0.1:0";
    Running::start(&["serve", db, "--listen", free, "--tls-cert", cert, "--tls-key", private])
}

fn sign_in(web: &Running, name: &str, password: &str) -> String {
    let public = "04".repeat(65);
    let body = format!(r#"{{"name": "{name}", "password": "{password}", "browser": "{public}"}}"#);
    post(web, "/api/sign-in", "", &body)
}

/// The headers of the page after a sign-in.
fn page_of(answer: &str) -> (&str, &str, String) {
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let cookie = answer.split("set-cookie: ").nth(1).unwrap().split(';').next().unwrap();
    let proof = answer.split(r#""proof":""#).nth(1).unwrap().split('"').next().unwrap();
    (cookie, proof, format!("Cookie: {cookie}\r\nX-Lobster-Proof: {proof}\r\n"))
}

/// WEB-09, WEB-18: a real end of the program, without a chance to clean up, at different moments of a
/// change of the password.
#[test]
fn a_kill_during_a_new_password_leaves_exactly_one_password() {
    let (dir, files) = shop("web-kill");
    let [db, cert, _] = &files;
    assert!(lobster(&["new", db], "").status.success());
    let mut old = "a first long sentence".to_owned();
    let add = ["web-account", "add", db, "anna", "--role", "write", "--from", "-"];
    assert!(lobster(&add, &old).status.success());
    let server = serve(&files);
    let start = || {
        let to = ["--server", &server.address, "--server-cert", cert];
        Running::start(&[&["web", db, "--listen", "127.0.0.1:0"], &to[..]].concat())
    };
    let file = |end: &str| dir.join(format!("shop.lobster.{end}"));
    let tokens = || fs::read_to_string(file("tokens")).unwrap().matches("\"anna\"").count();
    let mut web = start();
    // The first four stop at a step of the change, and the others after a time.
    for i in 0..10_u64 {
        let new = format!("another long sentence {i}");
        let answer = sign_in(&web, "anna", &old);
        let (_, _, head) = page_of(&answer);
        let before = fs::read(file("web-accounts")).unwrap();
        let mut stream = TcpStream::connect(&web.address).unwrap();
        let body = format!(r#"{{"old": "{old}", "new": "{new}"}}"#);
        stream.write_all(request(&web.host, "/api/password", &head, &body).as_bytes()).unwrap();
        let (sent, limit) = (Instant::now(), Duration::from_secs(3));
        let is_time = || match i {
            0 => file("web-accounts.new").exists(),
            1 => file("tokens.new").exists(),
            2 => tokens() == 2,
            3 => fs::read(file("web-accounts")).unwrap() != before,
            _ => sent.elapsed() > Duration::from_millis(i * 40),
        };
        while !is_time() && sent.elapsed() < limit {}
        web.stop();

        web = start();
        let [is_old, is_new] = [&old, &new].map(|password| {
            let answer = sign_in(&web, "anna", password);
            assert!(answer.starts_with("HTTP/1.1 200") || answer.starts_with("HTTP/1.1 401"));
            answer.starts_with("HTTP/1.1 200")
        });
        assert!(is_old != is_new, "{i}: old {is_old}, new {is_new}");
        assert_eq!(tokens(), 1, "{i}: the sign-in removes what the kill left");
        if is_new {
            old = new;
        }
    }
    drop((web, server));
    fs::remove_dir_all(&dir).unwrap();
}

/// WEB-01, WEB-06, WEB-19, WEB-25
#[test]
fn a_person_signs_in_and_the_logs_have_no_secret() {
    let (dir, files) = shop("web");
    let [db, cert, private] = &files;
    assert!(lobster(&["demo", db], "").status.success());
    let add = ["web-account", "add", db, "anna", "--role", "write", "--from", "-"];
    let output = lobster(&add, &format!("{PASSWORD}\n"));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    for text in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(text);
        assert!(!text.contains("lob_") && !text.contains(PASSWORD));
    }

    let free = "127.0.0.1:0";
    let server = serve(&files);
    let to = ["--server", &server.address, "--server-cert", cert];
    let refused = |args: &[&str], reason: &str| {
        let output = lobster(&[&["web", db], args].concat(), "");
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success() && error.contains(reason), "{args:?}: {error}");
    };
    let tls = ["--tls-cert", cert, "--tls-key", private];
    refused(&[&["--listen", "0.0.0.0:0"], &to[..]].concat(), "SRV-24");
    refused(&[&["--listen", "0.0.0.0:0"], &to[..], &tls[..]].concat(), "SRV-24");
    refused(&[], "--socket");
    refused(&["--server", &server.address], "--server-cert");
    refused(&["--socket", "x", "--server", &server.address], "--socket");

    let web = Running::start(&[&["web", db, "--listen", free], &to[..]].concat());
    assert!(sign_in(&web, "anna", "wrongmarker").starts_with("HTTP/1.1 401"));
    assert!(sign_in(&web, "markername", "x").starts_with("HTTP/1.1 401"));
    let answer = sign_in(&web, "anna", PASSWORD);
    let (cookie, proof, head) = page_of(&answer);
    let query = r#"{"query": "products | where name = \"Marker value\""}"#;
    let answer = post(&web, "/api/query", &head, query);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let answer = post(&web, "/api/query", &head, r#"{"query": "markercollection"}"#);
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(post(&web, "/api/markerpath", &head, "{}").starts_with("HTTP/1.1 404"));
    // The name and the content of an uploaded file, also when it cannot be read.
    for (extension, status) in [("csv", "200"), ("json", "422"), ("xlsx", "422")] {
        let job = format!(r#"{{"act": "look", "name": "markerfile", "extension": "{extension}"}}"#);
        let upload =
            request(&web.host, "/api/import", &head, &format!("{job}\nname\nmarkercell\n"));
        let upload = upload.replace("application/json", "application/octet-stream");
        let mut stream = TcpStream::connect(&web.address).unwrap();
        stream.write_all(upload.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with(&format!("HTTP/1.1 {status}")), "{extension}: {answer}");
    }

    // WEB-27: each start has a new address, and no log has it.
    let again = Running::start(&[&["web", db, "--listen", free], &to[..]].concat());
    let labels = [&web, &again].map(|web| web.host.split('.').next().unwrap().to_owned());
    assert!(labels[0].len() == 32 && labels[0] != labels[1]);
    let more = again.stop();
    let address = web.address.clone();
    let log = web.stop();
    assert!(log.contains(r#""route":"sign_in""#) && log.contains(r#""account":"anna""#), "{log}");
    let (_, cookie) = cookie.split_once('=').unwrap();
    let log = format!("{log}{more}{}", server.stop());
    for secret in ["marker", "Marker", "lob_", PASSWORD, cookie, proof, &labels[0], &labels[1]] {
        assert!(!log.contains(secret), "a log has {secret}");
    }
    assert!(TcpStream::connect(address).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

/// WEB-09, SRV-24: the start commands of docs/web.md, and a sign-out while the database server is gone.
#[test]
fn a_person_signs_out_when_the_server_at_the_socket_is_gone() {
    let (dir, [db, ..]) = shop("web-sock");
    assert!(lobster(&["demo", &db], "").status.success());
    let add = ["web-account", "add", &db, "anna", "--role", "write", "--from", "-"];
    assert!(lobster(&add, PASSWORD).status.success());
    let server = Running::start_in(&dir, &["serve", "shop.lobster", "--socket", "run"]);
    let args = ["web", "shop.lobster", "--socket", "run", "--listen", "127.0.0.1:0"];
    let web = Running::start_in(&dir, &args);
    let answer = sign_in(&web, "anna", PASSWORD);
    let (_, _, head) = page_of(&answer);
    let query = r#"{"query": "customers | agg count()"}"#;
    assert!(post(&web, "/api/query", &head, query).starts_with("HTTP/1.1 200"));

    server.stop();
    let answer = post(&web, "/api/query", &head, query);
    assert!(answer.starts_with("HTTP/1.1 50"), "{answer}");
    let answer = post(&web, "/api/sign-out", &head, "{}");
    assert!(answer.starts_with("HTTP/1.1 2"), "{answer}");
    // The same cookie and proof are worth nothing now, before and after a new start of the server.
    assert!(post(&web, "/api/me", &head, "{}").starts_with("HTTP/1.1 401"));
    let _server = Running::start_in(&dir, &["serve", "shop.lobster", "--socket", "run"]);
    assert!(post(&web, "/api/query", &head, query).starts_with("HTTP/1.1 401"));
    assert!(sign_in(&web, "anna", PASSWORD).starts_with("HTTP/1.1 200"));
    drop(web);
    fs::remove_dir_all(&dir).unwrap();
}
