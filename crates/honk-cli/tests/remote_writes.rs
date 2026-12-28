//! The commands that change a database on another computer. See `common/shop.rs`.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::Write;
use std::process::{Output, Stdio};
use std::sync::atomic::Ordering;

use common::secure::Secure;
use common::shop::{HOST, Shop, false_server, text, until};
use common::typed::RING;
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value as Json, json};

const UNKNOWN: &str = "nobody knows if the change is saved";
const PAY: &str = "update orders where id = 1 set name = \"paid\"";

/// Runs a command with a token, and returns what it prints.
fn good(shop: &Shop, token: &str, args: &[&str]) -> String {
    let output = run(shop, token, args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    text(&output.stdout)
}

/// The same for a command that must fail. The text has both outputs.
fn bad(shop: &Shop, token: &str, args: &[&str]) -> String {
    let output = run(shop, token, args);
    assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
    text(&output.stdout) + &text(&output.stderr)
}

fn run(shop: &Shop, token: &str, args: &[&str]) -> Output {
    shop.run(&[args, &["--token-file", token]].concat())
}

fn rows(shop: &Shop, query: &str) -> Json {
    let answer = good(shop, "read", &["query", HOST, query]);
    serde_json::from_str::<Json>(&answer).unwrap()["rows"].clone()
}

#[test]
fn the_shell_changes_a_server_and_a_file_in_the_same_way() {
    let shop = Shop::new("shell", &[]);
    fs::copy(shop.dir.join("db"), shop.dir.join("copy")).unwrap();
    let last = "orders | where id < 3 | select name";
    let lines = format!(
        "{PAY}\ninsert orders {{ name: \"new\", total: 2.50 }}\n{last}\nupdate orders where nam = 1 set \
         name = \"x\"\ndelete orders where true\n.undo 9999\n.undo x\norders | take 1\n.quit\n"
    );
    let shell = |args: &[&str], is_here: bool| {
        let mut child = shop.command(args).stdin(Stdio::piped()).spawn().unwrap();
        if !is_here {
            shop.carry(&child);
        }
        child.stdin.take().unwrap().write_all(lines.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        text(&output.stdout)
    };
    let there = shell(&["shell", HOST, "--token-file", "write"], false);
    let here = shell(&["shell", "copy"], true);
    for text in [&there, &here] {
        for part in [
            "1 record changed. To take it back, write: .undo ",
            "paid",
            "                      ^^^",
            "unknown field 'nam'",
            "use honk write --yes",
            "error: write the number",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    assert!(there.contains("Connected to anna@db.example.com:2222"), "{there}");
    assert_eq!(rows(&shop, "orders | agg count()"), json!([["4"]]));
    shop.is_clean();
}

#[test]
fn a_write_needs_its_right_and_a_yes_for_all_records() {
    let shop = Shop::new("write", &[]);
    let tried: Json =
        serde_json::from_str(&good(&shop, "write", &["write", HOST, PAY, "--dry-run"])).unwrap();
    assert_eq!((&tried["ran"][0]["writes"], &tried["committed"]), (&json!(1), &json!(false)));
    assert_eq!(rows(&shop, "orders | where name = \"paid\" | agg count()"), json!([["0"]]));

    assert!(bad(&shop, "read", &["write", HOST, PAY]).contains("forbidden"));
    fs::copy(shop.dir.join("db"), shop.dir.join("copy")).unwrap();
    let wrong = "update orders where nam = 1 set name = \"\"";
    let there: Json = serde_json::from_str(&bad(&shop, "write", &["write", HOST, wrong])).unwrap();
    assert_eq!(there["error"]["start"], json!(20));
    assert_eq!(there["error"]["position"], json!(1));
    let here = shop.command(&["write", "copy", wrong]).output().unwrap();
    assert_eq!(serde_json::from_slice::<Json>(&here.stdout).unwrap(), there);
    for token in ["write", "admin"] {
        let all = format!("update orders where true set name = \"{token}\"");
        let all = ["write", HOST, &all];
        let done = good(&shop, token, &[&all[..], &["--yes", "--reason", "why"]].concat());
        let done: Json = serde_json::from_str(&done).unwrap();
        assert_eq!(done["ran"][0]["writes"], json!(3));
    }
    let history = good(&shop, "write", &["history", HOST, "--limit", "1"]);
    assert!(history.contains(r#""by":"admin","reason":"why""#), "{history}");
    shop.is_clean();
}

#[test]
fn the_other_commands_change_the_server() {
    let shop = Shop::new("others", &[]);
    let done: Json = serde_json::from_str(&good(&shop, "write", &["write", HOST, PAY])).unwrap();
    let change = done["change"].to_string();
    assert!(good(&shop, "write", &["undo", HOST, &change]).contains(": 1 records"));
    assert_eq!(rows(&shop, "orders | where id = 1 | select name"), json!([["Bo"]]));

    assert_eq!(good(&shop, "write", &["zone", HOST, "Europe/Berlin"]), "Europe/Berlin\n");
    assert_eq!(good(&shop, "read", &["zone", HOST]), "Europe/Berlin\n");

    let add = ["field", "add", HOST, "orders", "note", "string", "--fill", "-"];
    let added = good(&shop, "write", &add);
    assert!(added.contains("3 records of orders get a value in note"), "{added}");
    good(&shop, "write", &["field", "add", HOST, "orders", "scan", "file"]);
    let rename =
        good(&shop, "write", &["field", "rename", HOST, "orders", "note", "text", "--yes"]);
    assert!(rename.contains("the new name is text"), "{rename}");
    good(&shop, "write", &["collection", "rename", HOST, "orders", "bills", "--yes"]);
    assert_eq!(rows(&shop, "bills | where text = \"-\" | agg count()"), json!([["3"]]));

    let schema =
        json!({ "changes": [{ "op": "create_index", "collection": "bills", "field": "name" }] });
    fs::write(shop.dir.join("schema.json"), schema.to_string()).unwrap();
    let applied = good(&shop, "write", &["schema", "apply", HOST, "--file", "schema.json"]);
    assert!(applied.contains(r#""committed":true"#), "{applied}");

    // A file can come from another person, so the command shows what is lost.
    let set_triggers = json!({ "op": "set_triggers", "collection": "bills", "triggers": [
        { "name": "a", "rule": "on insert do delete bills where id = 1" },
        { "name": "b", "rule": "on insert do delete bills where true" },
    ] });
    let set_schedules = json!({ "op": "set_schedules", "schedules": [
        { "name": "late", "rule": "every day at 09:00 do delete bills where true" },
    ] });
    for (change, loss) in [
        (json!({ "op": "purge", "collection": "bills", "id": "3" }), "removes bills 3 for ever"),
        (json!({ "op": "keep_history", "days": 1 }), "older than 1 days"),
        (json!({ "op": "remove_history" }), "removes the complete history"),
        (json!({ "op": "run", "action": "delete bills where true" }), "all records"),
        (json!({ "op": "set_roles", "roles": [] }), "replaces all roles"),
        (set_triggers, "lets 'b' change all records"),
        (set_schedules, "lets 'late' change all records"),
        (json!({ "op": "set_role", "name": "a", "rule": null, "expected": "b" }), "the role 'a'"),
    ] {
        fs::write(shop.dir.join("loss.json"), json!({ "changes": [change] }).to_string()).unwrap();
        let args = ["schema", "apply", HOST, "--file", "loss.json", "--token-file", "admin"];
        let output = shop.command(&args).output().unwrap();
        let shown = text(&output.stdout);
        assert!(shown.contains(loss) && shown.contains(HOST), "{output:?}");
        assert!(shown.contains("this file\n- "), "each loss has its line: {output:?}");
        assert!(text(&output.stderr).contains("--yes") && !output.status.success(), "{output:?}");
        assert!(!shop.dir.join("words").exists(), "ssh started");
    }
    let keep = json!({ "changes": [{ "op": "keep_history", "days": 9 }] }).to_string();
    fs::write(shop.dir.join("loss.json"), keep).unwrap();
    good(&shop, "admin", &["schema", "apply", HOST, "--file", "loss.json", "--yes"]);
    assert_eq!(rows(&shop, "bills | agg count()"), json!([["3"]]));

    // Another file replaces the first one, and a file here is never replaced.
    for (content, name) in [("one", "a.txt"), ("two", "ä b.txt")] {
        fs::write(shop.dir.join(name), content).unwrap();
        let put = ["file", "put", HOST, "bills", "1", "scan", name, "--type", "text/x-test"];
        assert!(good(&shop, "write", &put).contains(name));
    }
    let shown = rows(&shop, "bills | where id = 1 | select scan").to_string();
    assert!(shown.contains("text/x-test") && shown.contains("ä b.txt"), "{shown}");
    let get = ["file", "get", HOST, "bills", "1", "scan", "copy.txt"];
    assert_eq!(good(&shop, "read", &get), "wrote 3 bytes to copy.txt\n");
    assert_eq!(fs::read(shop.dir.join("copy.txt")).unwrap(), b"two");
    assert!(bad(&shop, "read", &get).contains("cannot write copy.txt"));
    bad(&shop, "read", &["file", "put", HOST, "bills", "1", "scan", "a.txt"]);

    assert!(bad(&shop, "write", &["memory", "create", HOST]).contains("only the owner"));
    good(&shop, "admin", &["memory", "create", HOST]);
    let note = good(&shop, "write", &["memory", "remember", HOST, "tax", "It is 19 percent."]);
    let id = serde_json::from_str::<Json>(&note).unwrap()["id"].as_str().unwrap().to_owned();
    assert!(good(&shop, "read", &["memory", "recall", HOST, "percent"]).contains("It is 19"));
    let forget = ["memory", "forget", HOST, &id, "--note-version"];
    assert!(bad(&shop, "write", &[&forget[..], &["2"]].concat()).contains("another version"));
    good(&shop, "write", &[&forget[..], &["1"]].concat());
    assert!(!good(&shop, "read", &["memory", "recall", HOST]).contains("It is 19"));

    // Only an admin can remove something for ever.
    let purge = ["purge", HOST, "bills", "2", "--yes"];
    assert!(bad(&shop, "write", &purge).contains("only the owner"));
    assert!(good(&shop, "admin", &purge).contains("removed bills 2"));
    let keep = ["history", HOST, "--keep", "30", "--yes"];
    assert!(bad(&shop, "write", &keep).contains("only the owner"));
    good(&shop, "admin", &keep);
    assert_eq!(rows(&shop, "bills | agg count()"), json!([["2"]]));
    shop.is_clean();
}

#[test]
fn an_import_makes_updates_and_links_records() {
    let shop = Shop::new("import", &[]);
    let file = |name: &str, text: &str| fs::write(shop.dir.join(name), text).unwrap();
    file("people.csv", "name,city\nBo,Rome\nCy,Oslo\n");
    let made = good(&shop, "write", &["import", HOST, "people.csv", "--into", "people"]);
    assert!(
        made.contains("imported 2 records into people") && made.contains("people (2"),
        "{made}"
    );

    file("people2.csv", "name,city,age\nBo,Paris,40\nDi,Bonn,30\n");
    let update = ["import", HOST, "people2.csv", "--into", "people", "--update-by", "name"];
    assert!(bad(&shop, "write", &update).contains("use --add-fields"));
    good(&shop, "write", &[&update[..], &["--add-fields"]].concat());
    let people = json!([["Bo", "Paris", "40"], ["Cy", "Oslo", null], ["Di", "Bonn", "30"]]);
    assert_eq!(rows(&shop, "people | sort name | select name, city, age"), people);

    file("visits.csv", "who,day\nDi,2026-01-02\nBo,2026-01-03\n");
    let visits = ["import", HOST, "visits.csv", "--into", "visits", "--link", "who=people.name"];
    assert!(bad(&shop, "read", &visits).contains("can only read"));
    good(&shop, "write", &visits);
    assert_eq!(rows(&shop, "visits | sort day | select who.city"), json!([["Bonn"], ["Paris"]]));
    let recipe = good(&shop, "write", &["import", HOST, "visits.csv"]);
    assert!(recipe.contains("Nothing is imported yet"), "{recipe}");

    // More than one request can have.
    let mut large = "name,text\n".to_owned();
    (0..60_000).for_each(|i| large += &format!("n{i},{}\n", "x".repeat(80)));
    file("large.csv", &large);
    let done = good(&shop, "write", &["import", HOST, "large.csv", "--into", "large"]);
    assert!(done.contains("needs two requests"), "{done}");
    assert_eq!(rows(&shop, "large | agg count()"), json!([["60000"]]));
    let history = good(&shop, "write", &["history", HOST, "--limit", "1"]);
    assert!(history.contains("import of a file"), "{history}");
    shop.is_clean();
}

#[test]
fn a_change_goes_out_one_time_and_nobody_says_that_it_is_not_saved() {
    let mut shop = Shop::empty("break");
    let write = ["write", HOST, PAY];
    // The connection ends, the server has a defect, and the answer is a wrong one.
    for (head, body, times) in [
        ("HTTP/1.1 200 OK\r\nContent-Length: 99", &b"{"[..], 1),
        (
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 41",
            br#"{"error":{"code":"internal","message":""}}"#,
            1,
        ),
        ("HTTP/1.1 200 OK\r\nContent-Length: 2", b"{}", 1),
        ("SSH-2.0-OpenSSH", b"", 1),
    ] {
        let count = false_server(&mut shop, head, body, times);
        let said = bad(&shop, "read", &write);
        assert!(said.contains(UNKNOWN) && said.contains(HOST), "{head}: {said}");
        assert_eq!(count.load(Ordering::SeqCst), 1, "{head}");
    }
    // Another program at the port makes no false success.
    let change = r#"{ "changes": [{ "op": "set_time_zone", "zone": "UTC" }] }"#;
    fs::write(shop.dir.join("zone.json"), change).unwrap();
    false_server(&mut shop, "HTTP/1.1 200 OK\r\nContent-Length: 2", b"{}", 1);
    let said = bad(&shop, "read", &["schema", "apply", HOST, "--file", "zone.json"]);
    assert!(said.contains(UNKNOWN), "{said}");
    // A dry run and a refusal saved nothing.
    let count = false_server(&mut shop, "HTTP/1.1 200 OK\r\nContent-Length: 99", b"{", 1);
    assert!(!bad(&shop, "read", &["write", HOST, PAY, "--dry-run"]).contains(UNKNOWN));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let old = br#"{"error":{"code":"invalid_request","message":"the request is not valid: unknown variant `run`"}}"#;
    let head = format!("HTTP/1.1 400 Bad Request\r\nContent-Length: {}", old.len()).leak();
    false_server(&mut shop, head, old, 1);
    let said = bad(&shop, "read", &["undo", HOST, "1"]);
    assert!(said.contains("older version") && !said.contains(UNKNOWN), "{said}");

    // A signal comes while the server is at work.
    for signal in [Signal::INT, Signal::TERM, Signal::HUP] {
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 99";
        let count = false_server(&mut shop, head, b"{", 0);
        let child = shop.start(&["write", HOST, PAY, "--token-file", "read"]);
        until("the request", || count.load(Ordering::SeqCst) == 1);
        kill_process(Pid::from_child(&child), signal).unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{signal:?}");
        assert!(text(&output.stderr).contains(UNKNOWN), "{signal:?}: {output:?}");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
    shop.is_clean();
}

#[test]
fn an_admin_sets_triggers_schedules_and_roles_as_in_a_file() {
    let home = Secure::new("rules");
    home.join_admin();
    let shop = &home.shop;
    // The admin is a person, because the token of an app cannot sign. All others are apps.
    let run = |who: &str, args: &[&str]| match who {
        "admin" => home.types(args, &[RING]),
        _ => run(shop, who, &[args, &["--server-cert", "cert"]].concat()),
    };
    let good = |who: &str, args: &[&str]| {
        let output = run(who, args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        text(&output.stdout)
    };
    let bad = |who: &str, args: &[&str]| {
        let output = run(who, args);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
        text(&output.stdout) + &text(&output.stderr)
    };
    fs::copy(shop.dir.join("db"), shop.dir.join("copy")).unwrap();
    let both = |args: &[&str]| {
        let there = good("admin", &[&[args[0], HOST], &args[1..]].concat());
        let here = shop.command(&[&[args[0], "copy"], &args[1..]].concat()).output().unwrap();
        assert_eq!(there, text(&here.stdout), "{args:?}: {here:?}");
        there
    };
    // Only a change on another computer asks. The old rule of a role needs a connection first.
    let said = bad("admin", &["role", HOST, "sales", "read orders"]);
    assert!(said.contains("now: no role\n  new: read orders\n") && said.contains(HOST), "{said}");
    for args in [
        &["trigger", HOST, "orders", "x", "on insert do delete orders where true"][..],
        &["schedule", HOST, "x", "every day at 09:00 do delete orders where true"],
    ] {
        let output = shop.command(args).output().unwrap();
        let said = text(&output.stdout) + &text(&output.stderr);
        assert!(said.contains("all records") && said.contains("--yes"), "{said}");
        assert!(said.contains(HOST) && !shop.dir.join("words").exists(), "{said}");
    }
    let pay = "on update when name = \"paid\" do insert orders { name: \"receipt\" }";
    assert_eq!(both(&["trigger", "orders", "pay", pay]), format!("orders pay: {pay}\n"));
    both(&[
        "schedule",
        "all",
        "every month on 3 at 04:05 do update orders where true set total = 1",
        "--yes",
    ]);
    let run = bad("admin", &["schedule", HOST, "all", "--run"]);
    assert!(run.contains("all records") && run.contains("nothing was changed"), "{run}");
    assert_eq!(both(&["schedule", "all", "--run", "--yes"]), "all: 3 writes\n");
    both(&["schedule", "all", "--remove"]);
    let late = "every month on 3 at 04:05 do delete orders where id = 1";
    let shown = both(&["schedule", "late", late]);
    assert!(shown.starts_with(&format!("late: {late}\n  next run: ")), "{shown}");
    assert_eq!(both(&["schedule", "late", "--run"]), "late: 1 writes\n");
    let left = good("read", &["query", HOST, "orders | agg count()"]);
    assert!(left.contains("[[\"2\"]]"), "{left}");
    both(&["role", "sales", "read orders", "--yes"]);
    let shown = both(&["role", "own", "write orders where name = me()", "--yes"]);
    assert_eq!(shown, "sales: read orders\nown: write orders where name = me()\n");
    assert_eq!(
        both(&["role", "sales", "--remove", "--yes"]),
        "own: write orders where name = me()\n"
    );
    for list in ["trigger", "schedule", "role"] {
        assert!(!both(&[list]).is_empty());
    }

    // Others see the triggers and scheduled actions, and cannot save them.
    let read = good("read", &["trigger", HOST]);
    assert_eq!(read, format!("orders pay: {pay}\n"));
    assert!(good("write", &["schedule", HOST]).contains("late: "));
    let said = bad("write", &["role", HOST]);
    assert!(said.ends_with("cannot see the roles. Use a token with the role admin\n"), "{said}");
    for args in [
        &["trigger", HOST, "orders", "pay", "--remove"][..],
        &["schedule", HOST, "late", "--remove"],
        &["schedule", HOST, "late", "--run"],
    ] {
        assert!(bad("write", args).contains("only the owner"), "{args:?}");
    }
    let remove = ["role", HOST, "own", "--remove", "--yes"];
    assert!(bad("write", &remove).contains("cannot see the roles"));
    assert!(
        bad("admin", &["role", HOST, "x", "--remove", "--yes"]).contains("there is no role 'x'")
    );
    assert_eq!(good("read", &["trigger", HOST]), read);
    shop.is_clean();
}
