//! `lobster shell` with a server on this computer: collections, records and the rights of each token.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::Write;
use std::process::{Output, Stdio};

use common::shop::{Shop, private, text};

const MAKE: &str = "\
.create people name: string, required, unique
.create tasks title: string, required, state: choice [new, done] = new, who: link people, due: date = today()
insert people { name: \"Ann\" }
insert tasks { title: \"call\", who: 1 }
.add tasks note: string, hours: decimal, indexed
tasks | where who.name = \"Ann\" and due = today() | select title, state
.schema
";

/// Types the lines, and returns what the shell prints.
fn shell(shop: &Shop, args: &[&str], lines: &str) -> Output {
    let args = [&["shell"], args].concat();
    let mut child = shop.command(&args).stdin(Stdio::piped()).spawn().unwrap();
    // A command that refuses its arguments reads nothing.
    let _ = child.stdin.take().unwrap().write_all(lines.as_bytes());
    child.wait_with_output().unwrap()
}

fn good(shop: &Shop, args: &[&str], lines: &str) -> String {
    let output = shell(shop, args, lines);
    assert!(output.status.success(), "{output:?}");
    text(&output.stdout)
}

fn bad(shop: &Shop, args: &[&str]) -> String {
    let output = shell(shop, args, "orders\n");
    assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
    text(&output.stderr)
}

#[test]
fn collections_work_the_same_in_a_file_at_a_port_and_at_a_socket() {
    let shop = Shop::new("make", &["--socket", "run"]);
    let port = format!("http://{}", shop.address);
    shop.finish(&["new", "file"]);
    let file = good(&shop, &["file"], MAKE);
    for part in [
        "made the collection people with 1 field\n",
        "made the collection tasks with 4 fields",
        "added the field note to tasks",
        "added the field hours to tasks",
        "1 rows",
        "  state: choice [new, done] = new",
        "  hours: decimal, indexed",
        "  note: string",
    ] {
        assert!(file.contains(part), "{part}: {file}");
    }
    assert!(!file.contains("error"), "{file}");

    let there = good(&shop, &[&port, "--token-file", "write"], MAKE);
    assert!(there.contains("Connected to 127.0.0.1:"), "{there}");
    let after = |text: &str| text[text.find("tasks (1 records)").unwrap()..].to_owned();
    assert!(!there.contains("error"), "{there}");
    assert!(after(&there).starts_with(after(&file).split("time zone").next().unwrap()), "{there}");

    let found = good(&shop, &["unix:run", "--token-file", "read"], "tasks | select title\n");
    assert!(found.contains("call"), "{found}");
    // The other commands use the same connection.
    let query = shop.command(&["query", &port, "tasks | agg count()", "--token-file", "read"]);
    let query = { query }.output().unwrap();
    assert!(text(&query.stdout).contains(r#""rows":[["1"]]"#), "{query:?}");
}

#[test]
fn the_server_decides_what_a_token_can_do() {
    let shop = Shop::new("rights", &[]);
    let port = format!("http://{}", shop.address);
    let role = ["role", &port, "clerk", "read orders where id < 3", "--yes"];
    let role = shop.command(&[&role[..], &["--token-file", "admin"]].concat()).output().unwrap();
    assert!(role.status.success(), "{role:?}");
    private(&shop.dir.join("clerk"), &shop.finish(&["token", "add", "db", "c", "--role", "clerk"]));

    let change = "\
.create new title: string
.add orders note: string
.rename orders bills
.rename orders.name title
insert orders { name: \"x\" }
delete orders where id = 1
.undo 1
orders | select name
";
    for (token, rows) in [("read", "3 rows"), ("clerk", "2 rows")] {
        let shown = good(&shop, &[&port, "--token-file", token], change);
        assert_eq!(shown.matches("error: ").count(), 7, "{token}: {shown}");
        assert!(shown.contains(rows), "{token}: {shown}");
    }

    // The token that can write asks before a role gets a new field. Nobody answers here.
    let asked =
        good(&shop, &[&port, "--token-file", "write"], ".add orders note: string\n.schema\n");
    assert!(asked.contains("Roles that can read the new field note of orders"), "{asked}");
    assert!(asked.contains("nobody can answer") && !asked.contains("  note: string"), "{asked}");
}

#[test]
fn a_wrong_line_changes_nothing_and_the_shell_goes_on() {
    let shop = Shop::empty("wrong");
    shop.finish(&["new", "file"]);
    let lines = "\
.create
.create tasks
.create tasks title
.create title: string
.create tasks title: strin
.create tasks title: string, title: int
.create tasks who: link nobody
.add tasks title: string
.rename tasks
.rename a b c
.drop tasks
.open other
.new other
.schema
";
    let shown = good(&shop, &["file"], lines);
    assert_eq!(shown.matches("error: ").count(), 13, "{shown}");
    assert!(shown.contains("the database has no collections"), "{shown}");
}

#[test]
fn a_wrong_address_or_certificate_gets_no_token() {
    let shop = Shop::new("address", &[]);
    let port = format!("http://{}", shop.address);
    let token = ["--token-file", "write"];
    for (args, reason) in [
        (&["http://10.0.0.5:7600"][..], "use ssh://HOST"),
        (&["https://127.0.0.1"], "--server-cert"),
        (&[&port, "--server-cert", "a.csv"], "--server-cert"),
        (&[&port, "--server-port", "7600"], "--server-port"),
        (&["unix:tmp"], "tmp"),
        (&["db"], "lobster shell unix:DIR"),
    ] {
        let args = if args == ["db"] { args.to_vec() } else { [args, &token].concat() };
        let error = bad(&shop, &args);
        assert!(error.contains(reason), "{args:?}: {error}");
    }
    let wrong = shop.command(&["shell", &port, "--token-file", "gone"]).output().unwrap();
    assert_eq!(wrong.status.code(), Some(1));
    // A script has no question for the token, so it needs the warning too.
    let output = shell(&shop, &[&port, "--token-file", "read"], ".quit\n");
    assert!(text(&output.stderr).contains("Nothing proves"), "{output:?}");
    // The commands that need `ssh` or the file say so.
    for args in [&["web-view", &port][..], &["check", &port], &["backup", "unix:run", "copy"]] {
        let output = shop.command(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(text(&output.stderr).contains("needs the file"), "{output:?}");
    }
}

/// A person answers at a terminal. A script gets the command that needs no answer.
#[test]
fn a_new_name_needs_a_yes() {
    let shop = Shop::empty("rename");
    shop.finish(&["new", "file"]);
    let lines =
        ".create tasks title: string\n.rename tasks jobs\n.rename tasks.title name\n.schema\n";
    let shown = good(&shop, &["file"], lines);
    for part in ["lobster collection rename --yes", "lobster field rename --yes", "title: string"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
}
