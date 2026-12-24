//! Runs `lobster web` and `lobster serve` as programs, with TLS between them.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::thread::{self, JoinHandle};

const LOBSTER: &str = env!("CARGO_BIN_EXE_lobster");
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
        let mut command = Command::new(LOBSTER);
        let mut child =
            command.args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut log = BufReader::new(child.stderr.take().unwrap());
        let mut first = String::new();
        log.read_line(&mut first).unwrap();
        let address: String =
            first.split("://").nth(1).expect(&first).split('"').next().unwrap().into();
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
    let mut command = Command::new(LOBSTER);
    let command = command.args(args).stdin(Stdio::piped());
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn post(server: &Running, path: &str, head: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(&server.address).unwrap();
    let (host, length) = (&server.host, body.len());
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
         Connection: close\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\
         {head}\r\n{body}"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// WEB-01, WEB-06, WEB-19, WEB-25
#[test]
fn a_person_signs_in_and_the_logs_have_no_secret() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("web");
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
    assert!(lobster(&["demo", &db], "").status.success());
    let add = ["web-account", "add", &db, "anna", "--role", "write", "--from", "-"];
    let output = lobster(&add, &format!("{PASSWORD}\n"));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    for text in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(text);
        assert!(!text.contains("lob_") && !text.contains(PASSWORD));
    }

    let free = "127.0.0.1:0";
    let server = Running::start(&[
        "serve",
        &db,
        "--listen",
        free,
        "--tls-cert",
        &cert,
        "--tls-key",
        &private,
    ]);
    let to = ["--server", &server.address, "--server-cert", &cert];
    let refused = |args: &[&str], reason: &str| {
        let output = lobster(&[&["web", &db], args].concat(), "");
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success() && error.contains(reason), "{args:?}: {error}");
    };
    let tls = ["--tls-cert", &cert, "--tls-key", &private];
    refused(&[&["--listen", "0.0.0.0:0"], &to[..]].concat(), "SRV-24");
    refused(&[&["--listen", "0.0.0.0:0"], &to[..], &tls[..]].concat(), "SRV-24");
    refused(&[], "--socket");
    refused(&["--server", &server.address], "--server-cert");
    refused(&["--socket", "x", "--server", &server.address], "--socket");

    let web = Running::start(&[&["web", &db, "--listen", free], &to[..]].concat());
    let public = "04".repeat(65);
    let sign_in = |name: &str, password: &str| {
        let body =
            format!(r#"{{"name": "{name}", "password": "{password}", "browser": "{public}"}}"#);
        post(&web, "/api/sign-in", "", &body)
    };
    assert!(sign_in("anna", "wrongmarker").starts_with("HTTP/1.1 401"));
    assert!(sign_in("markername", "x").starts_with("HTTP/1.1 401"));
    let answer = sign_in("anna", PASSWORD);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let cookie = answer.split("set-cookie: ").nth(1).unwrap().split(';').next().unwrap();
    let proof = answer.split(r#""proof":""#).nth(1).unwrap().split('"').next().unwrap();
    let head = format!("Cookie: {cookie}\r\nX-Lobster-Proof: {proof}\r\n");
    let query = r#"{"query": "products | where name = \"Marker value\""}"#;
    let answer = post(&web, "/api/query", &head, query);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let answer = post(&web, "/api/query", &head, r#"{"query": "markercollection"}"#);
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(post(&web, "/api/markerpath", &head, "{}").starts_with("HTTP/1.1 404"));

    // WEB-27: each start has a new address, and no log has it.
    let again = Running::start(&[&["web", &db, "--listen", free], &to[..]].concat());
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
