//! `lobster app-link`, the connection of the desktop app to a database on another computer.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::Ordering;

use common::shop::{HOST, Shop, false_server, text};
use rustix::process::{Signal, kill_process};
use serde_json::{Value as Json, json};

/// The desktop app with `lobster app-link`.
struct App {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl App {
    fn start(shop: &Shop, more: &[&str]) -> Self {
        let mut command = shop.command(&[&["app-link", HOST], more].concat());
        let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
        let mut app = Self { child, input, output: BufReader::new(output) };
        assert_eq!(app.next().0["version"], env!("CARGO_PKG_VERSION"));
        shop.carry(&app.child);
        app
    }

    /// With the token of this role.
    fn open(shop: &Shop, role: &str) -> Self {
        let mut app = Self::start(shop, &[]);
        assert_eq!(app.next().0["wants"], "token");
        let token = text(&fs::read(shop.dir.join(role)).unwrap());
        app.send(&json!({ "token": token.trim() }), b"");
        app
    }

    fn send(&mut self, head: &Json, body: &[u8]) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{head}").unwrap();
        input.write_all(body).unwrap();
    }

    /// The next frame, with its body.
    fn next(&mut self) -> (Json, Vec<u8>) {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let head: Json = serde_json::from_str(&line).expect(&line);
        let mut body = vec![0; head["bytes"].as_u64().unwrap() as usize];
        self.output.read_exact(&mut body).unwrap();
        (head, body)
    }

    fn ask(&mut self, call: &Json, body: &[u8]) -> (Json, Vec<u8>) {
        self.send(&json!({ "n": 1, "call": call, "bytes": body.len() }), body);
        self.next()
    }

    /// The end, with the text of `ssh` and of this program.
    fn end(mut self) -> (bool, String) {
        drop(self.input.take());
        let output = self.child.wait_with_output().unwrap();
        (output.status.success(), text(&output.stderr))
    }
}

#[test]
fn the_app_reads_and_writes_through_its_link() {
    let shop = Shop::new("link", &[]);
    let mut app = App::open(&shop, "write");
    assert_eq!(app.next().0["ready"]["token"]["role"], "write");
    let words = shop.words().join(" ");
    let token = text(&fs::read(shop.dir.join("write")).unwrap());
    assert!(words.contains("BatchMode=yes") && words.contains("StrictHostKeyChecking=yes"));
    assert!(!words.contains(token.trim()));
    assert_eq!(fs::read_to_string(shop.dir.join("asks")).unwrap(), "never\n");
    let line = fs::read(format!("/proc/{}/cmdline", app.child.id()));
    assert!(!line.is_ok_and(|line| text(&line).contains(token.trim())));

    let (head, body) = app.ask(&json!("query"), br#"{"query":"orders | sort id | select name"}"#);
    let answer: Json = serde_json::from_slice(&body).unwrap();
    assert_eq!((&head["n"], &head["status"]), (&json!(1), &json!(200)));
    assert_eq!(answer["rows"], json!([["Bo"], ["Cy"], ["D,e"]]));
    let (head, body) = app.ask(&json!("query"), br#"{"query":"orders | whre"}"#);
    assert_eq!(head["status"], 400);
    assert!(text(&body).contains("\"start\":9"), "{}", text(&body));
    assert!(text(&app.ask(&json!("schema"), b"").1).contains("\"orders\""));

    // Many at one time. Each answer has the number of its request.
    for n in 2..=8 {
        let body = format!(r#"{{"query":"orders | take 1 | select n = {n}"}}"#);
        app.send(&json!({ "n": n, "call": "query", "bytes": body.len() }), body.as_bytes());
    }
    for _ in 2..=8 {
        let (head, body) = app.next();
        let answer: Json = serde_json::from_slice(&body).unwrap();
        assert_eq!(answer["rows"][0][0].as_str().unwrap(), head["n"].to_string());
    }

    let change = |op: &str| {
        format!(
            r#"{{"changes":[{{"op":"{op}","collection":"orders","id":"1","expected":{{"name":"Bo"}}}}]}}"#
        )
    };
    let (head, _) = app.ask(&json!("write"), change("purge").as_bytes());
    assert!(head["error"].as_str().unwrap().contains("only add, change and delete"), "{head}");
    assert_eq!(head["is_unknown"], false);
    assert_eq!(app.ask(&json!("write"), change("delete").as_bytes()).0["status"], 200);
    // The same change again finds no record, so it saves nothing.
    assert_ne!(app.ask(&json!("write"), change("delete").as_bytes()).0["status"], 200);
    let history = app.ask(&json!("history"), br#"{"collection":"orders","id":"1"}"#);
    assert!(text(&history.1).contains(r#""changes":[{"#), "{history:?}");

    let file = shop.dir.join("out.csv");
    let export = |steps: &Json| {
        json!({ "export": {
            "path": file, "kind": "csv", "name": "Orders", "steps": steps, "zone": "UTC"
        } })
    };
    let query = br#"{"query":"orders | sort id"}"#;
    assert_eq!(app.ask(&export(&json!(["drop total"])), query).0["status"], 200);
    assert_eq!(fs::read_to_string(&file).unwrap(), "id,name\n2,Cy\n3,\"D,e\"\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    // It never replaces a file.
    assert!(app.ask(&export(&json!([])), query).0["error"].is_string());
    assert!(fs::read_to_string(&file).unwrap().starts_with("id,name\n"));
    let (is_good, errors) = app.end();
    assert!(is_good && errors.is_empty(), "{errors}");
    shop.is_clean();
}

#[test]
fn the_link_ends_with_the_app_and_never_asks() {
    let shop = Shop::new("ends", &[]);
    let mut app = App::open(&shop, "read");
    app.next();
    app.child.kill().unwrap();
    app.child.wait().unwrap();
    shop.is_clean();

    // The app goes away while it has the question for the token.
    let mut app = App::start(&shop, &[]);
    app.next();
    app.end();
    shop.is_clean();

    let mut app = App::open(&shop, "read");
    app.next();
    kill_process(shop.ssh(), Signal::KILL).unwrap();
    let ended = app.next().0["ended"].to_string();
    assert!(ended.contains("the SSH connection to anna@db.example.com:2222 ended"), "{ended}");
    assert!(!app.end().0);
    shop.is_clean();

    let mut app = App::open(&shop, "admin");
    let ended = app.next().0["ended"].to_string();
    assert!(ended.contains("The desktop app cannot use this role"), "{ended}");
    app.end();
    shop.is_clean();

    // Nothing after a frame of another form counts.
    let mut app = App::open(&shop, "read");
    app.next();
    app.send(&json!({ "n": 1, "call": "backup" }), b"");
    assert!(!app.end().0);
    shop.is_clean();

    // At a terminal, or with its output in a file, it has nobody to talk to.
    let output = shop.command(&["app-link", HOST]).output().unwrap();
    assert!(text(&output.stderr).contains("only for the desktop app"), "{output:?}");
    assert!(!shop.dir.join("words").exists());
}

#[test]
fn the_link_says_when_nobody_knows_if_a_change_was_saved() {
    let mut shop = Shop::empty("unknown");
    // Its answer is good for `info`. For a change, the connection ends before the answer.
    let info = br#"{"token":{"role":"write"}}"#;
    let asked = false_server(&mut shop, "HTTP/1.1 200 OK\r\nContent-Length: 26", info, 1);
    let mut app = App::start(&shop, &["--token-file", "read"]);
    assert_eq!(app.next().0["ready"]["token"]["role"], "write");
    shop.is_silent.store(true, Ordering::SeqCst);
    let before = asked.load(Ordering::SeqCst);
    let insert = br#"{"changes":[{"op":"insert","collection":"a","record":{}}]}"#;
    let (head, _) = app.ask(&json!("write"), insert);
    assert_eq!(head["is_unknown"], true, "{head}");
    assert_eq!(asked.load(Ordering::SeqCst), before + 1, "it was sent again");
    app.end();
    shop.is_clean();
}
