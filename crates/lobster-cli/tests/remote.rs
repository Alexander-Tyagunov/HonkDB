//! The commands that read a database on another computer, and its Web view. See `common/shop.rs`.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Stdio};

use common::dir::Dir;
use common::shop::{HOST, SSH, Shop, false_server, private, program, text, until};
use rustix::process::{Pid, Signal, kill_process};

#[test]
fn a_command_gives_the_same_as_with_the_file() {
    let shop = Shop::new("same", &[]);
    let query = "orders | sort -total | select id, name, total";
    // The server has the file open, so the local command uses a copy.
    fs::copy(shop.dir.join("db"), shop.dir.join("copy")).unwrap();
    for args in
        [&["export"][..], &["export", "--format", "csv"], &["export", "--step", "drop name"]]
    {
        let both = [("copy", &[][..]), (HOST, &["--token-file", "read"])].map(|(db, more)| {
            let args = [args, &[db, query], more].concat();
            if db == HOST { shop.run(&args) } else { shop.command(&args).output().unwrap() }
        });
        assert!(both[0].status.success() && !both[0].stdout.is_empty(), "{both:?}");
        assert_eq!(both[0], both[1]);
    }
    shop.is_clean();

    let words = shop.words();
    assert_eq!(words[words.len() - 4..], ["-p", "2222", "--", "anna@db.example.com"]);
    let secret = text(&fs::read(shop.dir.join("read")).unwrap());
    assert!(!words.join(" ").contains(secret.trim()));

    let found = shop.run(&["query", HOST, query, "--token-file", "read", "--max-rows", "1"]);
    let answer: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(answer["rows"], serde_json::json!([["2", "Cy", "12345678901.25"]]));
    let wrong = shop.run(&["query", HOST, "orders | whre x", "--token-file", "read"]);
    let answer: serde_json::Value = serde_json::from_slice(&wrong.stdout).unwrap();
    assert_eq!((answer["error"]["start"].as_u64(), wrong.status.code()), (Some(9), Some(1)));
    assert!(
        text(&shop.run(&["describe", HOST, "--token-file", "read"]).stdout).contains("orders (3")
    );
    let history = shop.run(&["history", HOST, "--token-file", "write", "--limit", "1"]);
    assert!(text(&history.stdout).starts_with(r#"{"changes":[{"change":"#), "{history:?}");

    // A wrong query makes no file, and a good one replaces none.
    let export =
        |query, name| shop.run(&["export", HOST, query, "-o", name, "--token-file", "read"]);
    assert!(!export("orders | whre", "new.csv").status.success());
    assert!(!shop.dir.join("new.csv").exists());
    assert!(export("orders", "new.csv").status.success());
    let before = fs::read(shop.dir.join("new.csv")).unwrap();
    assert!(!export("orders | take 1", "new.csv").status.success());
    assert_eq!(fs::read(shop.dir.join("new.csv")).unwrap(), before);
    shop.is_clean();
}

/// The same queries as for the server, see `tests/conformance/README.md`.
#[test]
fn a_query_gives_the_same_with_a_file_and_over_ssh() {
    let shop = Shop::new("language", &[]);
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/conformance/language.json");
    let cases: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    let (data, queries) = cases["cases"].as_array().unwrap().split_first().unwrap();
    let (body, token) = (data["json"].to_string(), fs::read(shop.dir.join("admin")).unwrap());
    let mut server = TcpStream::connect(&shop.address).unwrap();
    write!(
        server,
        "POST /v1/write HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        shop.address,
        text(&token).trim(),
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    server.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    // The server has the file open, so the local command uses a copy.
    fs::copy(shop.dir.join("db"), shop.dir.join("copy")).unwrap();
    for case in queries {
        let (json, wanted, name) = (&case["json"], &case["answer"], &case["name"]);
        let query = json["query"].as_str().unwrap();
        let mut options = Vec::new();
        for (option, value) in [("--params", &json["params"]), ("--max-rows", &json["max_rows"])] {
            if !value.is_null() {
                options.extend([option.to_owned(), value.to_string()]);
            }
        }
        if let Some(zone) = json["zone"].as_str() {
            options.extend(["--zone".to_owned(), zone.to_owned()]);
        }
        let options: Vec<_> = options.iter().map(String::as_str).collect();
        for (db, more) in [("copy", &[][..]), (HOST, &["--token-file", "write"])] {
            let args = [&["query"], &options[..], more, &["--", db, query]].concat();
            let output =
                if db == HOST { shop.run(&args) } else { shop.command(&args).output().unwrap() };
            let answer: serde_json::Value =
                serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
            assert_eq!(output.status.success(), wanted["status"] == 200, "{name}: {answer}");
            if output.status.success() {
                for part in ["columns", "types", "rows"] {
                    assert_eq!(answer[part], wanted["has"][part], "{db}, {name}");
                }
                let is_truncated = wanted["has"]["stats"]["truncated"] == true;
                assert_eq!(answer["stats"]["truncated"], is_truncated, "{db}, {name}");
            } else {
                assert_eq!(answer["error"]["code"], wanted["code"], "{db}, {name}: {answer}");
                for part in ["start", "end"] {
                    let place = &wanted["has"]["error"][part];
                    assert_eq!(&answer["error"][part], place, "{db}, {name}: {answer}");
                }
            }
        }
    }
    shop.is_clean();
}

/// Starts `lobster web-view --app` and returns its line.
fn web_view(shop: &Shop, token: &str) -> (Child, serde_json::Value) {
    let mut command = shop.command(&["web-view", HOST, "--app", "--token-file", token]);
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    shop.carry(&child);
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    (child, serde_json::from_str(&line).unwrap())
}

/// Signs in as the page does, and returns the status.
fn sign_in(told: &serde_json::Value) -> String {
    let host = told["link"].as_str().unwrap().split('/').nth(2).unwrap();
    let port = host.split(':').nth(1).unwrap();
    let (password, public) = (&told["password"], "04".repeat(65));
    let body = format!(r#"{{"name":"web-view","password":{password},"browser":"{public}"}}"#);
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    let length = body.len();
    write!(
        stream,
        "POST /api/sign-in HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.lines().next().unwrap().to_owned()
}

#[test]
fn the_web_view_keeps_the_token_in_the_memory_and_leaves_nothing() {
    let shop = Shop::new("web-view", &[]);
    let token = text(&fs::read(shop.dir.join("write")).unwrap());

    // The worst end: nothing of the program runs after it.
    let (mut child, told) = web_view(&shop, "write");
    assert!(sign_in(&told).contains(" 200 "));
    let [folder] = &shop.folders()[..] else { panic!("one folder") };
    assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).unwrap().map(Result::unwrap) {
        names.push(entry.file_name().into_string().unwrap());
        if entry.file_type().unwrap().is_file() {
            assert!(!text(&fs::read(entry.path()).unwrap()).contains(token.trim()));
        }
    }
    names.sort();
    // There are no accounts, so there is also no encrypted form of the token.
    assert_eq!(names, ["lobster.sock", "open.html"]);
    child.kill().unwrap();
    child.wait().unwrap();
    shop.is_clean();

    // The usual ends.
    let (mut child, _) = web_view(&shop, "read");
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    shop.is_clean();
    let (mut child, _) = web_view(&shop, "read");
    kill_process(Pid::from_child(&child), Signal::TERM).unwrap();
    assert!(child.wait().unwrap().success());
    shop.is_clean();

    // The connection ends, and nothing starts a new one.
    let (mut child, _) = web_view(&shop, "read");
    let input = child.stdin.take();
    kill_process(shop.ssh(), Signal::KILL).unwrap();
    let ended = child.wait_with_output().unwrap();
    assert!(!ended.status.success());
    assert!(text(&ended.stderr).contains("the SSH connection to anna@db.example.com:2222 ended"));
    drop(input);
    shop.is_clean();

    // A browser gets no admin.
    let (mut child, told) = web_view(&shop, "admin");
    assert!(told["error"].as_str().unwrap().contains("role admin"), "{told}");
    assert!(!child.wait().unwrap().success());
    shop.is_clean();
}

#[test]
fn ssh_goes_away_when_the_command_dies_and_does_not_obey() {
    let shop = Shop::new("dies", &[]);
    // It ignores the first signal, as a program that hangs.
    let script = SSH.replace("exec /bin/sleep 60", "trap '' TERM\nwhile :; do /bin/sleep 1; done");
    program(&shop.dir.join("bin/ssh"), &script);
    let (mut child, _) = web_view(&shop, "read");
    child.kill().unwrap();
    child.wait().unwrap();
    shop.is_clean();
}

#[test]
fn only_the_server_with_the_certificate_gets_the_token() {
    let certs = Dir::new(Path::new("/tmp").join(format!("lr-certs-{}", std::process::id())));
    let [mine, other] = ["mine", "other"].map(|name| {
        let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let [cert, key] = ["cert", "key"].map(|end| certs.join(format!("{name}-{end}")));
        private(&cert, made.cert.pem().as_bytes());
        private(&key, made.signing_key.serialize_pem().as_bytes());
        [cert, key].map(|path| path.to_str().unwrap().to_owned())
    });
    let shop = Shop::new("tls", &["--tls-cert", &mine[0], "--tls-key", &mine[1]]);
    let ask = |more: &[&str]| {
        shop.run(&[&["query", HOST, "orders", "--token-file", "read"], more].concat())
    };
    assert!(ask(&["--server-cert", &mine[0]]).status.success());
    let wrong = ask(&["--server-cert", &other[0]]);
    assert!(text(&wrong.stderr).contains("not the one of --server-cert"), "{wrong:?}");
    assert!(!ask(&[]).status.success());
    shop.is_clean();

    // The same for the port of this computer, which needs no `ssh`.
    let here = |scheme: &str, cert: &[&str]| {
        let address = format!("{scheme}://{}", shop.address);
        let args = [&["query", &address, "orders", "--token-file", "read"], cert].concat();
        shop.command(&args).output().unwrap()
    };
    assert!(here("https", &["--server-cert", &mine[0]]).status.success());
    let wrong = here("https", &["--server-cert", &other[0]]);
    assert!(text(&wrong.stderr).contains("not the one of --server-cert"), "{wrong:?}");
    assert!(!here("http", &[]).status.success());
}

#[test]
fn an_address_is_never_an_option_a_file_or_a_program_of_this_folder() {
    let shop = Shop::empty("words");
    let fails = |args: &[&str], reason: &str| {
        let output = shop.command(args).output().unwrap();
        assert!(!output.status.success() && output.stdout.is_empty(), "{args:?}");
        assert!(text(&output.stderr).contains(reason), "{args:?}: {output:?}");
        assert!(!shop.dir.join("words").exists(), "{args:?}: ssh started");
    };
    for wrong in ["ssh://-oProxyCommand=x", "ssh://a b", "ssh://a;b", "ssh://a\nb", "SSH://$(x)"] {
        fails(&["query", wrong, "orders", "--token-file", "read"], "can have only letters");
    }
    fails(&["query", "ssh://anna:secret@db", "orders"], "must not have a password");
    for command in [
        &["check"][..],
        &["new"],
        &["demo"],
        &["serve"],
        &["mcp"],
        &["upgrade"],
        &["repair"],
        &["token", "list"],
        &["web-account", "list"],
        &["key", "remove"],
    ] {
        fails(&[command, &[HOST]].concat(), "needs the file of the database");
    }
    fails(&["backup", "db", HOST], "needs the file of the database");
    // The question about these comes before the connection, and nobody can answer it here.
    for args in [
        &["history", HOST, "--keep", "none"][..],
        &["purge", HOST, "orders", "1"],
        &["write", HOST, "delete orders where true"],
    ] {
        let output = shop.command(args).output().unwrap();
        assert!(text(&output.stdout).contains(HOST) && !output.status.success(), "{output:?}");
        assert!(text(&output.stderr).contains("--yes"), "{args:?}: {output:?}");
        assert!(!shop.dir.join("words").exists(), "{args:?}: ssh started");
    }
    fails(&["query", HOST, "orders", "--role", "x"], "The token has its own role");
    fails(&["--key-file", "x", "query", HOST, "orders"], "for a file on this computer");
    fails(&["query", "db", "orders", "--server-port", "1"], "only for a server");
    fails(&["export", HOST, "orders", "-f", "xlsx"], "needs a name");

    // The current folder has a program with the name ssh, and PATH leads there.
    program(&shop.dir.join("ssh"), SSH);
    for path in ["", ".", ":", "./:"] {
        let mut command = shop.command(&["describe", HOST, "--token-file", "read"]);
        let output = command.env("PATH", path).output().unwrap();
        assert!(text(&output.stderr).contains("there is no program ssh in PATH"), "{output:?}");
        assert!(!shop.dir.join("words").exists(), "{path}");
    }
    assert!(shop.folders().is_empty());
}

#[test]
fn a_signal_leaves_no_part_of_an_export() {
    let mut shop = Shop::empty("signal");
    let rows = [&b"{\"columns\":[\"id\"],\"types\":[\"int\"]}\n"[..], &b"[\"1\"]\n".repeat(50_000)];
    let rows = rows.concat();
    let part = [format!("{:x}\r\n", rows.len()).as_bytes(), &rows, b"\r\n"].concat().leak();
    false_server(&mut shop, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked", part, 0);
    let file = shop.dir.join("out.csv");
    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        let export = ["export", HOST, "orders", "-o", "out.csv", "--token-file", "read"];
        let mut child = shop.start(&export);
        until("some rows", || fs::metadata(&file).is_ok_and(|data| data.len() > 0));
        kill_process(Pid::from_child(&child), signal).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(1), "{signal:?}");
        assert!(!file.exists(), "{signal:?}");
        shop.is_clean();
    }
}

#[test]
fn a_false_server_cannot_control_the_terminal_or_fill_the_memory() {
    let mut shop = Shop::empty("false");
    let describe = &["describe", HOST, "--token-file", "read"][..];

    let body = b"orders\x1b]0;x\x07\xc2\x9b31m\n";
    false_server(&mut shop, "HTTP/1.1 200 OK\r\nContent-Length: 18", body, 1);
    let output = shop.run(describe);
    assert_eq!(text(&output.stdout), "orders\\u001b]0;x\\u0007\\u009b31m\n", "{output:?}");

    let body = br#"{"error":{"code":"x","message":"a\u001b[2Jb\nerror: c"}}"#;
    false_server(&mut shop, "HTTP/1.1 400 Bad Request\r\nContent-Length: 56", body, 1);
    let output = shop.run(describe);
    assert_eq!(text(&output.stderr), "error: a\\u001b[2Jb\\u000aerror: c\n");

    for (head, reason) in [
        (
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://x/\r\nContent-Length: 0",
            "never does",
        ),
        ("HTTP/1.1 200 OK\r\nContent-Length: 99999999999", "too large"),
        ("HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2", "wrong length"),
        ("HTTP/1.1 200 OK\r\nContent-Length: 1", "longer than its length"),
        ("SSH-2.0-OpenSSH", "not HTTP"),
    ] {
        false_server(&mut shop, head, b"two", 1);
        let output = shop.run(describe);
        assert!(text(&output.stderr).contains(reason), "{head}: {output:?}");
        assert!(output.stdout.is_empty() && !output.status.success());
    }

    // A line without an end, and rows without a last line.
    let part: &[u8] = [&b"100000\r\n"[..], &vec![b' '; 1 << 20], b"\r\n"].concat().leak();
    let chunks = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked";
    false_server(&mut shop, chunks, part, 1000);
    let export = ["export", HOST, "orders", "-o", "out.csv", "--token-file", "read"];
    let output = shop.run(&export);
    assert!(text(&output.stderr).contains("a line without an end"), "{output:?}");
    let rows = b"2f\r\n{\"columns\":[\"id\"],\"types\":[\"int\"]}\n[\"1\"]\n[\"2\"]\n\r\n0\r\n\r\n";
    false_server(&mut shop, chunks, rows, 1);
    let output = shop.run(&export);
    assert!(text(&output.stderr).contains("did not send all rows"), "{output:?}");
    assert!(!shop.dir.join("out.csv").exists());

    shop.is_clean();
}
