//! A real server gets input that needs many levels or many values. It must answer and go on.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Stdio};

use serde_json::{Value as Json, json};

/// Stops the server also when the test fails.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn post(address: &str, token: &str, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    // The server can answer before it has all of the body.
    let _ = stream.write_all(request.as_bytes());
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.split(' ').nth(1).expect("the server gave no answer").parse().unwrap();
    (status, answer)
}

fn call(tool: &str, arguments: &Json) -> String {
    let params = json!({ "name": tool, "arguments": arguments });
    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params }).to_string()
}

#[test]
fn deep_input_never_stops_the_server() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("deep");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("shop.lobster");
    let run = |command: &[&str], args: &[&str]| {
        let output = common::lobster().args(command).arg(&db).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["demo"], &[]);
    assert!(run(&["repair"], &[]).contains("nothing to repair"));
    let reader = run(&["token", "add"], &["reader"]).trim().to_owned();
    let admin = run(&["token", "add"], &["admin", "--role", "admin"]).trim().to_owned();
    let child = common::lobster()
        .arg("serve")
        .arg(&db)
        .args(["--listen", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = Server(child);
    let mut log = BufReader::new(server.0.stderr.take().unwrap());
    let mut first = String::new();
    log.read_line(&mut first).unwrap();
    let address = first.split("http://").nth(1).unwrap().split('"').next().unwrap().to_owned();
    std::thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));

    // The deepest computed field that is permitted, and one with a level more.
    let set = |levels: usize| {
        let expression = format!("price{}", " + 1".repeat(levels - 1));
        let computed = json!([{ "name": "deep", "expression": expression }]);
        let change =
            json!({ "op": "set_computed", "collection": "products", "computed": computed });
        post(&address, &admin, "/v1/write", &json!({ "changes": [change] }).to_string())
    };
    let (status, answer) = set(101);
    assert!(status == 400 && answer.contains("too deep"), "{answer}");
    let (status, answer) = set(100);
    assert_eq!(status, 200, "{answer}");

    let sum = |name: &str, n: usize| format!("{name}{} > 0", format!(" + {name}").repeat(n));
    for (query, expected) in [
        (format!("products | agg n = count() | where {}", sum("n", 986)), 400),
        (format!("products | agg n = count() | where {}", sum("n", 98)), 200),
        (format!("products | where {}", sum("price", 986)), 400),
        (format!("products | where {}", sum("deep", 986)), 400),
        (format!("products | where {} | take 1", sum("deep", 98)), 200),
        (format!("products | select x = {} | take 1", sum("deep", 98)), 200),
        (format!("products | sort {} | take 1", sum("deep", 98)), 200),
        (format!("products | group x = {} | agg max(deep)", sum("deep", 98)), 200),
        (format!("products{}", " | where price > 0".repeat(3000)), 400),
        (format!("products{} | take 1", " | where price > 0".repeat(99)), 200),
        (format!("products | where {}price{} > 0", "(".repeat(900), ")".repeat(900)), 400),
        (format!("products | where {}true", "not ".repeat(900)), 400),
        (format!("products | where id = 0{} | take 1", " or id = 1".repeat(490)), 200),
    ] {
        let short = &query[..60];
        let body = json!({ "query": query });
        let (status, answer) = post(&address, &reader, "/v1/query", &body.to_string());
        assert_eq!(status, expected, "{short}: {answer}");
        let (status, answer) = post(&address, &reader, "/mcp", &call("query", &body));
        let is_error = answer.contains(r#""isError":true"#);
        assert_eq!((status, is_error), (200, expected == 400), "{short}: {answer}");
    }

    let nested = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
    for (value, expected) in
        [(nested(100), 400), (nested(1_000_000), 400), (list(100_001), 413), (list(2_000_000), 413)]
    {
        let query = format!(r#"{{"query":"products | take 1","params":{{"a":{value}}}}}"#);
        let params = format!(r#"{{"name":"query","arguments":{query}}}"#);
        let mcp = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{params}}}"#);
        for (path, body) in [("/v1/query", &query), ("/v1/write", &query), ("/mcp", &mcp)] {
            let (status, answer) = post(&address, &admin, path, body);
            assert_eq!(status, expected, "{path}: {answer}");
        }
    }
    let query = format!(r#"{{"query":"products | take 1","params":{{"a":{}}}}}"#, list(50_000));
    let agent = format!(r#"{{"id":1,"params":{query}}}"#);
    let (status, answer) = post(&address, &reader, "/mcp", &agent);
    assert!(status == 413 && answer.contains("/mcp can have 50000"), "{answer}");
    assert!(server.0.try_wait().unwrap().is_none(), "the server stopped");
    let body = json!({ "query": "products | take 1" }).to_string();
    assert_eq!(post(&address, &reader, "/v1/query", &body).0, 200);
}
