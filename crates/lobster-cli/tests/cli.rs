//! Runs the real `lobster` command: import and export, and the write gate of the MCP server.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const LOBSTER: &str = env!("CARGO_BIN_EXE_lobster");

/// An empty directory for one test.
fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn lobster(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(LOBSTER).current_dir(dir).args(args).output().unwrap();
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn import_keeps_the_data_and_export_gives_it_back() {
    let dir = directory("import");
    fs::write(dir.join("people.csv"), "Id,Full Name,ZIP,Due\n7,Ann,02134,10.50\n9,Bo,10001,\n")
        .unwrap();
    // One id is missing, and one order of fields differs.
    fs::write(
        dir.join("visits.jsonl"),
        "{\"id\":4,\"person\":7,\"on\":\"2025-01-02\"}\n{\"on\":null,\"person\":9}\n",
    )
    .unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "people.csv", "--into", "people"]);
    let link = ["--into", "visits", "--link", "person=people"];
    lobster(&dir, &[&["import", "a.lobster", "visits.jsonl"], &link[..]].concat());

    let people = lobster(&dir, &["export", "a.lobster", "people"]);
    assert_eq!(
        people,
        "{\"id\":7,\"full_name\":\"Ann\",\"zip\":\"02134\",\"due\":10.5}\n\
         {\"id\":9,\"full_name\":\"Bo\",\"zip\":\"10001\",\"due\":null}\n"
    );
    let visits = lobster(&dir, &["query", "a.lobster", "visits | select id, person.zip, on"]);
    let visits: Value = serde_json::from_str(&visits).unwrap();
    assert_eq!(visits["rows"], json!([[4, "02134", "2025-01-02"], [5, "10001", null]]));

    fs::write(dir.join("people.jsonl"), &people).unwrap();
    lobster(&dir, &["new", "b.lobster"]);
    lobster(&dir, &["import", "b.lobster", "people.jsonl", "--into", "people"]);
    assert_eq!(lobster(&dir, &["export", "b.lobster", "people"]), people);
}

#[test]
fn check_reports_damage_and_a_lost_meta_page() {
    let dir = directory("check");
    let rows: String = (1..=500).map(|i| format!("{i},Name {i}\n")).collect();
    fs::write(dir.join("people.csv"), format!("id,name\n{rows}")).unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "people.csv", "--into", "people"]);
    assert!(lobster(&dir, &["check", "a.lobster"]).starts_with("no damage: 500 records"));

    let path = dir.join("a.lobster");
    let good = fs::read(&path).unwrap();
    let check = |file: &[u8]| {
        fs::write(&path, file).unwrap();
        let args = ["check", "a.lobster"];
        let output = Command::new(LOBSTER).current_dir(&dir).args(args).output().unwrap();
        (output.status.success(), String::from_utf8(output.stderr).unwrap())
    };
    let mut lost = good.clone();
    lost[100] ^= 1;
    let (is_good, message) = check(&lost);
    assert!(is_good && message.contains("one of the two meta pages"), "{message}");

    let place = good.windows(8).rposition(|bytes| bytes == b"Name 250").unwrap();
    let mut damaged = good;
    damaged[place] ^= 1;
    let (is_good, message) = check(&damaged);
    assert!(!is_good && message.contains("checksum"), "{message}");
}

/// Opens an MCP session, calls the tools and returns the results.
fn mcp(dir: &Path, flags: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut server = Command::new(LOBSTER)
        .current_dir(dir)
        .args(["mcp", "a.lobster"])
        .args(flags)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut request = |method: &str, params: Value| -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        writeln!(input, "{message}").unwrap();
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    };
    let client = json!({ "name": "test", "version": "1" });
    request(
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client }),
    );
    let call = |(name, args): &(&str, Value)| {
        request("tools/call", json!({ "name": name, "arguments": args }))
    };
    let results = calls.iter().map(call).collect();
    drop(input);
    assert!(server.wait().unwrap().success());
    results
}

#[test]
fn an_agent_writes_only_with_permission_and_only_whole_batches() {
    let dir = directory("mcp");
    lobster(&dir, &["new", "a.lobster"]);
    let create = json!({ "op": "create_collection", "collection": "notes",
        "fields": [{ "name": "text", "type": "string" }] });
    let insert = json!({ "op": "insert", "collection": "notes", "record": { "text": "hi" } });
    let wrong = json!({ "op": "insert", "collection": "notes", "record": { "txt": "hi" } });

    let refused = mcp(&dir, &[], &[("write", json!({ "changes": [create] }))]);
    assert!(refused[0]["error"].is_object(), "{refused:?}");

    let results = mcp(
        &dir,
        &["--allow-writes"],
        &[
            ("write", json!({ "changes": [create, insert] })),
            ("write", json!({ "changes": [insert, wrong] })),
            ("query", json!({ "query": "notes | agg count()" })),
        ],
    );
    assert_eq!(results[0]["result"]["isError"], false, "{results:?}");
    assert_eq!(results[1]["result"]["isError"], true, "{results:?}");
    let text = results[2]["result"]["content"][0]["text"].as_str().unwrap();
    let rows = &serde_json::from_str::<Value>(text).unwrap()["rows"];
    assert_eq!(*rows, json!([[1]]));
}
