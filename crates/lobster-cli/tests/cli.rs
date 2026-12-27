//! Runs the real `lobster` command: import and export, and the write gate of the MCP server.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::directory;
use serde_json::{Value, json};

fn lobster(dir: &Path, args: &[&str]) -> String {
    let output = common::lobster().current_dir(dir).args(args).output().unwrap();
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_version_has_the_commit() {
    let text = lobster(&directory("version"), &["--version"]);
    let start = concat!("lobster ", env!("CARGO_PKG_VERSION"), " (");
    let commit = text.trim_end().strip_prefix(start).and_then(|text| text.strip_suffix(')'));
    let commit = commit.unwrap_or_else(|| panic!("{text}"));
    let id = commit.strip_suffix(", changed").unwrap_or(commit);
    let is_id = [40, 64].contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
    assert!(is_id || commit == "unknown", "{text}");
    // A checkout has a commit. An archive of the source has none.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    if !root.join(".git").exists() || std::env::var_os("LOBSTER_COMMIT").is_some() {
        return;
    }
    let git =
        std::process::Command::new("git").arg("-C").arg(root).args(["rev-parse", "HEAD"]).output();
    if let Ok(output) = git {
        assert_eq!(id, String::from_utf8(output.stdout).unwrap().trim());
    }
}

#[test]
fn an_encrypted_database_opens_only_with_its_secret() {
    let dir = directory("key");
    let run = |args: &[&str], variable: &str, input: &str| {
        let mut child = common::lobster()
            .current_dir(&dir)
            .args(args)
            .env("LOBSTER_KEY_FILE", variable)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let output = child.wait_with_output().unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    };
    let works = |args: &[&str]| {
        let (is_ok, text) = run(args, "", "");
        assert!(is_ok, "{args:?}: {text}");
        text
    };
    let fails = |args: &[&str]| {
        let (is_ok, text) = run(args, "", "");
        assert!(!is_ok, "{args:?}: {text}");
        text
    };
    fs::write(dir.join("a.csv"), "id,name\n1,Known Text\n").unwrap();
    // The variable names a file that does not exist yet.
    assert!(run(&["key", "new", "k1"], "k1", "").0);
    works(&["new", "a.lobster"]);
    works(&["import", "a.lobster", "a.csv", "--into", "people"]);
    let text = works(&["key", "set", "a.lobster", "--new-key-file", "k1"]);
    assert!(text.contains("experimental") && text.contains("NOT encrypted"), "{text}");
    fs::remove_file(dir.join("a.lobster.before-upgrade")).unwrap();

    let query = ["query", "a.lobster", "people | select name"];
    assert!(fails(&query).contains("--key-file"));
    assert!(works(&[&query[..], &["--key-file", "k1"]].concat()).contains("Known Text"));
    assert!(run(&query, "k1", "").1.contains("Known Text"));
    for command in [&["backup", "a.lobster", "b.lobster"][..], &["upgrade", "a.lobster"]] {
        assert!(run(command, "k1", "").0);
    }
    for file in ["a.lobster", "b.lobster", "a.lobster.before-upgrade"] {
        let bytes = fs::read(dir.join(file)).unwrap();
        assert!(!bytes.windows(5).any(|text| text == b"Known"), "{file}");
    }
    fs::remove_file(dir.join("a.lobster.before-upgrade")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(!run(&query, "k1", "").1.contains("chmod"));
        fs::set_permissions(dir.join("k1"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(run(&query, "k1", "").1.contains("chmod 600 k1"));
        fs::set_permissions(dir.join("k1"), fs::Permissions::from_mode(0o600)).unwrap();
    }

    // A change to a password from the standard input. A short one is refused.
    let set = ["key", "set", "a.lobster", "--new-password-file", "-"];
    assert!(run(&set, "k1", "short\n").1.contains("less than 15 characters"));
    assert!(run(&set, "k1", "correct horse battery\n").0);
    assert!(!run(&query, "k1", "").0);
    fs::write(dir.join("p"), "correct horse battery\r\n").unwrap();
    let with_password = |args: &[&str]| works(&[args, &["--password-file", "p"]].concat());
    assert!(with_password(&query).contains("Known Text"));
    // The backup still has the old key, and can replace the database.
    let restore = ["restore", "b.lobster", "a.lobster", "--replace", "--key-file", "k1"];
    works(&restore);
    assert!(run(&query, "k1", "").0);
    works(&["key", "remove", "a.lobster", "--key-file", "k1"]);
    assert!(works(&query).contains("Known Text"));
    // A key for a database without encryption can mean that somebody replaced it.
    assert!(run(&query, "k1", "").1.contains("is not encrypted"));
}

#[test]
fn a_file_goes_in_a_record_and_comes_back() {
    let dir = directory("file");
    {
        let db = lobster_core::Database::create(dir.join("a.lobster")).unwrap();
        db.change(|writer| {
            let fields = json!([{ "name": "scan", "type": "file" }]);
            writer.create_collection("bills", serde_json::from_value(fields).unwrap())?;
            writer.insert("bills", None, &[lobster_core::Value::Null])
        })
        .unwrap();
    }
    // Another test can start a program at this moment. Its process has a copy of the lock until the
    // program runs.
    let start = Instant::now();
    let is_free = || {
        let output = common::lobster().current_dir(&dir).args(["describe", "a.lobster"]).output();
        output.unwrap().status.success()
    };
    while !is_free() {
        assert!(start.elapsed() < Duration::from_secs(10), "the database stays locked");
    }
    fs::write(dir.join("März.pdf"), [0, 1, 255]).unwrap();
    let field = ["a.lobster", "bills", "1", "scan"];
    let put = |rest: &[&str]| lobster(&dir, &[&["file", "put"], &field[..], rest].concat());
    assert_eq!(put(&["März.pdf"]), "saved März.pdf (3 bytes)\n");
    let get = [&["file", "get"], &field[..], &["b.pdf"]].concat();
    lobster(&dir, &get);
    assert_eq!(fs::read(dir.join("b.pdf")).unwrap(), [0, 1, 255]);
    // It never replaces a file.
    let output = common::lobster().current_dir(&dir).args(&get).output().unwrap();
    assert!(!output.status.success());
    put(&["März.pdf", "--name", "other", "--type", "text/html"]);
    let shown = lobster(&dir, &["query", "a.lobster", "bills | select scan"]);
    let wanted = concat!(
        r#"{"name":"other","type":"text/html","size":3,"#,
        r#""sha256":"26a66b061e8f48f39927c312f25293959729eee95978e2892d49d3512a5cc092"}"#
    );
    assert!(shown.contains(wanted), "{shown}");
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
        "{\"id\":\"7\",\"full_name\":\"Ann\",\"zip\":\"02134\",\"due\":\"10.5\"}\n\
         {\"id\":\"9\",\"full_name\":\"Bo\",\"zip\":\"10001\",\"due\":null}\n"
    );
    let visits = lobster(&dir, &["query", "a.lobster", "visits | select id, person.zip, on"]);
    let visits: Value = serde_json::from_str(&visits).unwrap();
    assert_eq!(visits["rows"], json!([["4", "02134", "2025-01-02"], ["5", "10001", null]]));

    fs::write(dir.join("people.jsonl"), &people).unwrap();
    lobster(&dir, &["new", "b.lobster"]);
    lobster(&dir, &["import", "b.lobster", "people.jsonl", "--into", "people"]);
    assert_eq!(lobster(&dir, &["export", "b.lobster", "people"]), people);
}

#[test]
fn a_column_becomes_a_choice() {
    let dir = directory("choice");
    fs::write(dir.join("bills.csv"), "state,total\nsent,1\n,2\ndraft,3\nsent,4\n").unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    let import = ["import", "a.lobster", "bills.csv", "--into", "bills", "--choice", "State"];
    lobster(&dir, &import);
    let schema = lobster(&dir, &["describe", "a.lobster"]);
    assert!(schema.contains("choice [sent, draft]"), "{schema}");
    // The order of the list is the order of a sort.
    let query = "bills | where state != null | sort state | select total";
    let rows: Value = serde_json::from_str(&lobster(&dir, &["query", "a.lobster", query])).unwrap();
    assert_eq!(rows["rows"].as_array().unwrap().last().unwrap(), &json!(["3"]));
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
        let output = common::lobster().current_dir(&dir).args(args).output().unwrap();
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

/// Runs a command that must fail, and returns its message.
fn refused(dir: &Path, args: &[&str]) -> String {
    let output = common::lobster().current_dir(dir).args(args).output().unwrap();
    assert!(!output.status.success(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn restore_checks_first_and_keeps_the_earlier_database() {
    let dir = directory("restore");
    let import = |name: &str| {
        fs::write(dir.join("people.jsonl"), format!("{{\"name\":\"{name}\"}}\n")).unwrap();
        lobster(&dir, &["import", "a.lobster", "people.jsonl", "--into", "people"]);
    };
    let names = |file: &str| {
        let result = lobster(&dir, &["query", file, "people | select name | sort name"]);
        serde_json::from_str::<Value>(&result).unwrap()["rows"].clone()
    };
    lobster(&dir, &["new", "a.lobster"]);
    import("Ann");
    lobster(&dir, &["backup", "a.lobster", "b.lobster"]);
    import("Bo");
    assert!(refused(&dir, &["backup", "a.lobster", "b.lobster"]).contains("exists already"));
    assert_eq!(names("b.lobster"), json!([["Ann"]]));

    // A new place needs no flag. An existing database does.
    lobster(&dir, &["restore", "b.lobster", "c.lobster"]);
    assert_eq!(names("c.lobster"), json!([["Ann"]]));
    assert!(refused(&dir, &["restore", "b.lobster", "a.lobster"]).contains("--replace"));
    let replace = ["restore", "b.lobster", "a.lobster", "--replace"];

    // A damaged backup changes nothing.
    let good = fs::read(dir.join("b.lobster")).unwrap();
    let mut bad = good.clone();
    let place = bad.windows(3).rposition(|bytes| bytes == b"Ann").unwrap();
    bad[place] ^= 1;
    fs::write(dir.join("b.lobster"), bad).unwrap();
    assert!(refused(&dir, &replace).contains("checksum"));
    assert_eq!(names("a.lobster"), json!([["Ann"], ["Bo"]]));
    assert!(!dir.join("a.lobster.restore").exists());

    fs::write(dir.join("b.lobster"), good).unwrap();
    lobster(&dir, &replace);
    assert_eq!(names("a.lobster"), json!([["Ann"]]));
    assert_eq!(names("a.lobster.before-restore"), json!([["Ann"], ["Bo"]]));
    assert!(refused(&dir, &replace).contains("before-restore"));
}

#[test]
fn upgrade_keeps_the_earlier_database() {
    let dir = directory("upgrade");
    lobster(&dir, &["demo", "a.lobster"]);
    let before = lobster(&dir, &["describe", "a.lobster"]);
    let message = lobster(&dir, &["upgrade", "a.lobster"]);
    assert!(message.contains("a.lobster.before-upgrade"), "{message}");
    assert_eq!(lobster(&dir, &["describe", "a.lobster"]), before);
    assert_eq!(lobster(&dir, &["describe", "a.lobster.before-upgrade"]), before);
    assert!(refused(&dir, &["compact", "a.lobster"]).contains("Move it away first"));
}

/// Opens an MCP session, calls the tools and returns the results.
#[test]
fn the_owner_sets_changes_and_removes_a_trigger() {
    let dir = directory("trigger");
    fs::write(dir.join("notes.csv"), "text,size\na,1\n").unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "notes.csv", "--into", "notes"]);
    let rule = "on insert when size > 1 do delete notes where size = 1";
    let set = |rule| lobster(&dir, &["trigger", "a.lobster", "notes", "one", rule]);
    assert_eq!(
        set("on delete do delete notes where true"),
        "notes one: on delete do delete notes where true\n"
    );
    assert_eq!(set(rule), format!("notes one: {rule}\n"));
    assert!(lobster(&dir, &["describe", "a.lobster"]).contains(&format!("trigger one: {rule}")));
    assert!(refused(&dir, &["trigger", "a.lobster", "notes", "one"]).contains("give a rule"));
    let remove = ["trigger", "a.lobster", "notes", "one", "--remove"];
    assert_eq!(lobster(&dir, &remove), "");
    assert!(refused(&dir, &remove).contains("has no trigger 'one'"));
}

#[test]
fn the_owner_changes_the_schema_with_a_file() {
    let dir = directory("schema");
    fs::write(dir.join("notes.csv"), "text,size\na,1\nb,2\n").unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "notes.csv", "--into", "notes"]);
    let apply = ["schema", "apply", "a.lobster", "--file", "changes.json"];
    assert!(refused(&dir, &apply).contains("cannot read changes.json"));
    let index = r#"{"op": "create_index", "collection": "notes", "field": "text"}"#;
    let before = lobster(&dir, &["describe", "a.lobster"]);
    for (wrong, expected) in [
        ("{".to_owned(), "has no correct changes"),
        (r#"{"changes": [], "changes": []}"#.to_owned(), "has no correct changes"),
        (r#"{"changes": [{"op": "none"}]}"#.to_owned(), "has no correct changes"),
        // The first change is correct, but nothing of the file is saved.
        (format!(r#"{{"changes": [{index}, {}]}}"#, index.replace("text", "none")), "none"),
    ] {
        fs::write(dir.join("changes.json"), &wrong).unwrap();
        let error = refused(&dir, &apply);
        assert!(error.contains(expected), "{wrong}: {error}");
        assert_eq!(lobster(&dir, &["describe", "a.lobster"]), before, "{wrong}");
    }
    fs::write(dir.join("changes.json"), format!(r#"{{"changes": [{index}]}}"#)).unwrap();

    // Nothing happens while a server has the file.
    lobster(&dir, &["user", "add", "a.lobster", "test", "--role", "read"]);
    let serve = ["serve", "a.lobster", "--listen", "127.0.0.1:0"];
    let server = common::lobster().current_dir(&dir).args(serve).stderr(Stdio::piped()).spawn();
    let mut server = common::Server(server.unwrap());
    let mut log = BufReader::new(server.stderr.take().unwrap());
    let mut first = String::new();
    log.read_line(&mut first).unwrap();
    assert!(first.contains("http://"), "{first}");
    let error = refused(&dir, &apply);
    assert!(error.contains("stop it, and try again"), "{error}");
    assert!(!error.contains("no limits"), "{error}");
    drop(server);
    assert_eq!(lobster(&dir, &["describe", "a.lobster"]), before);

    let output = common::lobster().current_dir(&dir).args(apply).output().unwrap();
    let notice = String::from_utf8(output.stderr).unwrap();
    assert!(notice.contains("needs about its size in memory"), "{notice}");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["committed"], true);
    assert_ne!(lobster(&dir, &["describe", "a.lobster"]), before);
}

#[test]
fn the_owner_sets_tries_and_removes_a_scheduled_action() {
    let dir = directory("schedule");
    fs::write(dir.join("notes.csv"), "text,size\na,1\nb,2\n").unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "notes.csv", "--into", "notes"]);
    let rule = "every month on last at 23:30 do delete notes where size = 1";
    let shown = lobster(&dir, &["schedule", "a.lobster", "clean", rule]);
    assert!(shown.starts_with(&format!("clean: {rule}\n  next run: ")), "{shown}");
    assert_eq!(lobster(&dir, &["schedule", "a.lobster", "clean", "--run"]), "clean: 1 writes\n");
    let remove = ["schedule", "a.lobster", "clean", "--remove"];
    assert_eq!(lobster(&dir, &remove), "");
    assert!(refused(&dir, &remove).contains("no scheduled action 'clean'"));
}

#[test]
fn the_owner_sets_a_role_and_looks_at_the_data_with_it() {
    let dir = directory("role");
    fs::write(dir.join("notes.csv"), "text,owner\na,anna\nb,bob\n").unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    lobster(&dir, &["import", "a.lobster", "notes.csv", "--into", "notes"]);
    let rule = "write notes where owner = me()";
    assert_eq!(lobster(&dir, &["role", "a.lobster", "own", rule]), format!("own: {rule}\n"));
    assert!(lobster(&dir, &["describe", "a.lobster"]).contains(&format!("role own: {rule}")));
    let query = ["query", "a.lobster", "notes | select text", "--role", "own", "--user"];
    let ask = |user: &str| lobster(&dir, &[&query[..], &[user]].concat());
    assert!(ask("anna").contains(r#"[["a"]]"#) && ask("bob").contains(r#"[["b"]]"#));
    // The command asks as a client with this role, so it gets the answer of such a client.
    let error = refused(&dir, &["query", "a.lobster", "notes", "--role", "x"]);
    assert!(error.contains("the role of this client does not work"), "{error}");
    assert!(error.contains("lobster role") && !error.contains("'x'"), "{error}");

    let note = |owner: &str| {
        let record = json!({ "text": "new", "owner": owner });
        let insert = json!({ "op": "insert", "collection": "notes", "record": record });
        ("write", json!({ "changes": [insert] }))
    };
    let flags = ["--allow-writes", "--role", "own", "--user", "anna"];
    let answers = mcp(&dir, &flags, &[note("anna"), note("bob")]);
    assert_eq!(answers[0]["result"]["isError"], false, "{answers:?}");
    assert_eq!(answers[1]["result"]["isError"], true, "{answers:?}");

    let token = ["user", "add", "a.lobster", "anna@example.com", "--role", "own"];
    assert!(lobster(&dir, &token).contains("lob_"));
    assert!(lobster(&dir, &["user", "list", "a.lobster"]).contains("own"));
    assert!(refused(&dir, &["role", "a.lobster", "own", "--remove"]).contains("anna@example.com"));
    lobster(&dir, &["user", "remove", "a.lobster", "anna@example.com"]);
    assert_eq!(lobster(&dir, &["role", "a.lobster", "own", "--remove"]), "");
}

fn mcp(dir: &Path, flags: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut server = common::lobster()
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
    assert_eq!(*rows, json!([["1"]]));
}

#[test]
fn the_owner_can_read_the_history_and_take_back_what_an_agent_did() {
    let dir = directory("history");
    lobster(&dir, &["new", "a.lobster"]);
    let create = json!({ "op": "create_collection", "collection": "notes",
        "fields": [{ "name": "text", "type": "string" }] });
    let insert = json!({ "op": "insert", "collection": "notes", "record": { "text": "hi" } });
    let delete = json!({ "op": "delete", "collection": "notes", "id": 1 });
    let hide = json!({ "op": "remove_history" });
    let results = mcp(
        &dir,
        &["--allow-writes"],
        &[
            ("write", json!({ "changes": [create, insert] })),
            ("write", json!({ "changes": [delete], "reason": "not needed" })),
            ("write", json!({ "changes": [hide] })),
            ("history", json!({ "limit": 1 })),
        ],
    );
    assert_eq!(results[2]["result"]["isError"], true, "{results:?}");
    let text = results[3]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(r#""change":3,"#) && text.contains("not needed"), "{text}");

    let log = lobster(&dir, &["history", "a.lobster", "--change", "3"]);
    assert!(log.contains(r#""by":"agent""#), "{log}");
    assert!(log.contains(r#""before":{"text":"hi"},"after":null"#), "{log}");
    assert!(lobster(&dir, &["undo", "a.lobster", "3"]).contains("1 records"));
    assert!(lobster(&dir, &["query", "a.lobster", "notes"]).contains(r#"[["1","hi"]]"#));
    lobster(&dir, &["purge", "a.lobster", "notes", "1"]);
    let log = lobster(&dir, &["history", "a.lobster", "notes", "1"]);
    assert!(log.contains("purged") && !log.contains("hi\""), "{log}");
    assert!(lobster(&dir, &["history", "a.lobster", "--keep", "7"]).contains("for 7 days"));
    lobster(&dir, &["check", "a.lobster"]);
}

#[test]
fn a_recipe_and_an_excel_export_work() {
    let dir = directory("recipe");
    let sales = "Sales of the year;;\nBuyer;Total;Day\n\
        ann@x.org;1.234,50 \u{20ac};31.12.2026\nbo@x.org;2,00 \u{20ac};1.1.2027\n";
    fs::write(dir.join("sales.csv"), sales).unwrap();
    lobster(&dir, &["new", "a.lobster"]);
    let recipe = lobster(&dir, &["import", "a.lobster", "sales.csv"]);
    assert!(recipe.contains("number total with comma\ndate day as day.month.year"), "{recipe}");
    assert!(!lobster(&dir, &["describe", "a.lobster"]).contains("sales"));

    fs::write(dir.join("a.recipe"), recipe + "update by buyer\n").unwrap();
    for _ in 0..2 {
        lobster(&dir, &["import", "a.lobster", "sales.csv", "--recipe", "a.recipe"]);
    }
    let query = "sales | where total > 100";
    let steps = ["--step", "drop id", "--step", "set year = year(day)"];
    let export = [&["export", "a.lobster", query, "-o", "a.xlsx"], &steps[..]].concat();
    lobster(&dir, &export);
    lobster(&dir, &["import", "a.lobster", "a.xlsx", "--into", "best"]);
    let best = lobster(&dir, &["export", "a.lobster", "best", "--format", "csv"]);
    assert_eq!(best, "id,buyer,total,day,year\n1,ann@x.org,1234.5,2026-12-31,2026\n");
    // An export never replaces a file.
    let again = common::lobster().current_dir(&dir).args(export).output().unwrap();
    assert!(!again.status.success());
}

/// Other programs start escape sequences with these characters.
#[test]
fn the_data_cannot_control_the_terminal() {
    let dir = directory("terminal");
    lobster(&dir, &["new", "a.lobster"]);
    let bad = "a\u{1b}[31mb\u{7f}c\u{9b}2Jd\u{9d}0;x\u{7}";
    let changes = json!([
        { "op": "create_collection", "collection": "notes", "fields": [
            { "name": "text", "type": "string", "default": bad },
            { "name": "kind", "type": "string" }
        ] },
        { "op": "insert", "collection": "notes", "record": { "kind": bad } }
    ]);
    lobster(&dir, &["history", "a.lobster", "--keep", "30"]);
    mcp(&dir, &["--allow-writes"], &[("write", json!({ "changes": changes }))]);
    let is_clean = |text: &str| !text.chars().any(|c| c.is_control() && c != '\n');
    for args in [
        &["query", "a.lobster", "notes"][..],
        &["describe", "a.lobster"],
        &["history", "a.lobster", "notes", "1"],
    ] {
        let output = lobster(&dir, args);
        assert!(output.contains("9b2J"), "{args:?}: {output:?}");
        assert!(is_clean(&output), "{args:?}: {output:?}");
    }
    let rows: Value =
        serde_json::from_str(&lobster(&dir, &["query", "a.lobster", "notes | select kind"]))
            .unwrap();
    assert_eq!(rows["rows"], json!([[bad]]));
    let output = common::lobster().args(["query", bad, "x"]).output().unwrap();
    assert!(is_clean(&String::from_utf8_lossy(&output.stderr)), "{output:?}");
}

#[test]
fn an_agent_can_cancel_a_query() {
    let dir = directory("cancel");
    lobster(&dir, &["new", "a.lobster"]);
    let create = json!({ "op": "create_collection", "collection": "notes",
        "fields": [{ "name": "text", "type": "string" }] });
    let insert = json!({ "op": "insert", "collection": "notes", "record": { "text": "Some" } });
    // One message can have 50,000 values.
    let mut calls = vec![("write", json!({ "changes": vec![insert; 5000] })); 11];
    calls[0].1 = json!({ "changes": [create] });
    let answers = mcp(&dir, &["--allow-writes"], &calls);
    assert!(answers.iter().all(|answer| answer["result"]["isError"] == false));

    let mut server = common::lobster()
        .current_dir(&dir)
        .args(["mcp", "a.lobster"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut send = |message: Value| writeln!(input, "{message}").unwrap();
    let query = |id: u32, text: &str| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": "query", "arguments": { "query": text } } })
    };
    let client = json!({ "name": "test", "version": "1" });
    send(json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params":
        { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client } }));
    lines.next().unwrap().unwrap();
    // They need all places, and much more time than this test permits.
    let slow = vec!["lower(text) != \"b\""; 400].join(" and ");
    for id in 1..=4 {
        send(query(id, &format!("notes | where {slow} | agg count()")));
    }
    for id in 1..=4 {
        send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": { "requestId": id } }));
    }
    let start = Instant::now();
    send(query(5, "notes | take 1"));
    let is_answer = |line: &String| line.contains("\"id\":5,");
    assert!(lines.map(Result::unwrap).any(|line| is_answer(&line)));
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    drop(input);
    server.wait().unwrap();
}

#[test]
fn a_pattern_runs_on_texts_and_on_a_field() {
    let dir = directory("pattern");
    let run = |args: &[&str]| {
        let output = common::lobster().current_dir(&dir).args(args).output().unwrap();
        (output.status.success(), String::from_utf8(output.stdout).unwrap())
    };
    let (is_ok, text) = run(&["pattern", r"[A-Z]{2}-\d+", "DE-1"]);
    assert!(is_ok && text.contains("a digit 0-9") && text.contains("fits: DE-1"), "{text}");
    let (is_ok, text) = run(&["pattern", r"[A-Z]{2}-\d+", "é-1", "DE"]);
    assert!(!is_ok && text.contains("from character 1: é-1") && text.contains("ends too early"));
    let (is_ok, text) = run(&["pattern", "é(b"]);
    assert!(!is_ok && text == "  é(b\n   ^\n", "{text}");
    assert!(run(&["demo", "shop.lobster"]).0);
    let field = ["--db", "shop.lobster", "--field", "customers.email"];
    let (is_ok, text) = run(&[&["pattern", "--json", ".*@.*"][..], &field].concat());
    let answer: Value = serde_json::from_str(&text).unwrap();
    assert!(is_ok && answer["column"]["fits"] == 5000, "{text}");
    let (is_ok, text) = run(&[&["pattern", "x"][..], &field].concat());
    assert!(!is_ok && text.contains("0 values fit, 5000 do not"), "{text}");
}
