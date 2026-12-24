//! Runs `lobster serve` as a program and looks at it from outside.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;

const LOBSTER: &str = env!("CARGO_BIN_EXE_lobster");
const WRITERS: usize = 20;
const WRITES: usize = 20;

fn lobster(command: &[&str], db: &Path, args: &[&str]) -> Output {
    Command::new(LOBSTER).args(command).arg(db).args(args).output().unwrap()
}

/// Returns the status of the answer.
fn post(address: &str, token: &str, path: &str, body: &str) -> u16 {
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

/// Another program has the port on the other address of this computer.
#[test]
fn the_server_does_not_share_its_port() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("port");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("shop.lobster");
    assert!(lobster(&["new"], &db, &[]).status.success());
    let other = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    let port = other.local_addr().unwrap().port();
    let refused = lobster(&["serve"], &db, &["--listen", &format!("127.0.0.1:{port}")]);
    assert!(!refused.status.success());
    let error = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(error.contains(&format!("cannot listen on [::1]:{port}")), "{error}");
}

#[test]
fn the_program_keeps_its_file_its_secrets_and_the_good_writes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("server");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("shop.lobster");
    assert!(lobster(&["demo"], &db, &[]).status.success());
    let output = lobster(&["token", "add"], &db, &["test", "--role", "write"]);
    let token = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    assert!(token.starts_with("lob_"));

    // All addresses without TLS: it names the danger and does not start.
    let refused = lobster(&["serve"], &db, &["--listen", "0.0.0.0:0"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--without-tls"));

    let mut server = Command::new(LOBSTER)
        .arg("serve")
        .arg(&db)
        .args(["--listen", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = BufReader::new(server.stderr.take().unwrap());
    let mut first = String::new();
    log.read_line(&mut first).unwrap();
    let address = first.split("http://").nth(1).unwrap().split('"').next().unwrap().to_owned();
    // A client can use what the log shows. It is an address and not a name.
    let local: SocketAddr = address.parse().unwrap();
    assert!(local.ip().is_loopback() && !first.contains("localhost"), "{first}");
    assert!(first.contains(&format!("http://[::1]:{}", local.port())), "{first}");
    let log = thread::spawn(move || {
        let mut text = String::new();
        log.read_to_string(&mut text).unwrap();
        text
    });

    // A second process cannot open the file.
    let second = lobster(&["serve"], &db, &["--listen", "127.0.0.1:0"]);
    assert!(!second.status.success());

    // One write in ten has a field that does not exist. Only that one fails.
    thread::scope(|scope| {
        for writer in 0..WRITERS {
            let (address, token) = (&address, &token);
            scope.spawn(move || {
                for write in 0..WRITES {
                    let is_bad = (writer + write) % 10 == 0;
                    let field = if is_bad { "no_such_field" } else { "name" };
                    let body = format!(
                        r#"{{"changes": [{{"op": "update", "collection": "products", "id": {}, "record": {{"{field}": "Secretvalue {writer} {write}"}}}}]}}"#,
                        writer + 1
                    );
                    let status = post(address, token, "/v1/write", &body);
                    assert_eq!(status, if is_bad { 400 } else { 200 });
                }
            });
        }
    });
    let query = r#"{"query": "products | where name = \"Secretvalue 1 19\""}"#;
    assert_eq!(post(&address, &token, "/v1/query", query), 200);
    assert_eq!(post(&address, "lob_wrongtoken", "/v1/query", query), 401);

    server.kill().unwrap();
    server.wait().unwrap();
    let log = log.join().unwrap();
    assert!(log.lines().count() >= WRITERS * WRITES, "{log}");
    for secret in ["Secretvalue", "no_such_field", "wrongtoken", token.as_str()] {
        assert!(!log.contains(secret), "the log has {secret}");
    }

    // The last good write of each writer is in the file.
    for writer in 0..WRITERS {
        let last = (0..WRITES).rev().find(|write| (writer + write) % 10 != 0).unwrap();
        let query = format!("products | where name = \"Secretvalue {writer} {last}\"");
        let output = lobster(&["query"], &db, &[&query]);
        assert!(String::from_utf8_lossy(&output.stdout).contains("Secretvalue"), "{writer}");
    }
    assert!(lobster(&["check"], &db, &[]).status.success());
    fs::remove_dir_all(&dir).unwrap();
}
