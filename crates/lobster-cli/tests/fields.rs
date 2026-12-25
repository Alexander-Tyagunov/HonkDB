//! Runs `lobster field add`, and imports with a column that has no field or that has files.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Stdio;

use common::{TestDir, directory};
use lobster_core::{Database, Field, File, Type, Value};

/// Runs a command that nobody can answer. Returns whether it worked, and its text.
fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let mut command = common::lobster();
    let output = command.current_dir(dir).args(args).stdin(Stdio::null()).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(text).unwrap())
}

fn good(dir: &Path, args: &[&str]) -> String {
    let (is_good, text) = run(dir, args);
    assert!(is_good, "{args:?}: {text}");
    text
}

fn refused(dir: &Path, args: &[&str]) -> String {
    let (is_good, text) = run(dir, args);
    assert!(!is_good, "{args:?}: {text}");
    text
}

/// A database with two people and one bill.
fn shop(name: &str) -> TestDir {
    let dir = directory(name);
    fs::write(dir.join("people.csv"), "name\nAnn\nBo\n").unwrap();
    fs::write(dir.join("bills.csv"), "person,total\n1,5\n").unwrap();
    good(&dir, &["new", "a.lobster"]);
    good(&dir, &["import", "a.lobster", "people.csv", "--into", "people"]);
    let link = ["--into", "bills", "--link", "person=people"];
    good(&dir, &[&["import", "a.lobster", "bills.csv"], &link[..]].concat());
    dir
}

const ADD: [&str; 3] = ["field", "add", "a.lobster"];

fn add<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    [&ADD[..], rest].concat()
}

#[test]
fn the_owner_adds_a_field() {
    let dir = shop("field-add");
    let text = good(&dir, &add(&["people", "score", "int", "--fill", "-5", "--required"]));
    assert!(text.contains("2 records of people get a value in score"), "{text}");
    let rows = good(&dir, &["query", "a.lobster", "people | where score = -5 | agg count()"]);
    assert!(rows.contains("[[2]]"), "{rows}");

    let text = good(&dir, &add(&["bills", "paid_by", "link people"]));
    assert!(text.contains("has(bills.person)"), "{text}");
    good(&dir, &add(&["people", "plan", "choice [free, paid]", "--default", "free", "--indexed"]));

    let text = refused(&dir, &add(&["people", "code", "string", "--required"]));
    assert!(text.contains("2 records") && text.contains("fill"), "{text}");
    let text = refused(&dir, &add(&["people", "age", "int", "--fill", "old"]));
    assert!(text.contains("'old' is not a int"), "{text}");
    refused(&dir, &add(&["people", "True", "int"]));
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(schema.contains("plan") && !schema.contains("code"), "{schema}");
    good(&dir, &["check", "a.lobster"]);
}

#[test]
fn a_script_must_say_yes_for_the_roles() {
    let dir = shop("field-roles");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    let phone = add(&["people", "phone", "string"]);
    let text = refused(&dir, &phone);
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    assert!(!good(&dir, &["describe", "a.lobster"]).contains("phone"));
    good(&dir, &[&phone[..], &["--roles-can-use"]].concat());
    // No role can use the other collection.
    good(&dir, &add(&["bills", "note", "string"]));
}

#[test]
fn an_import_adds_no_field_without_a_yes() {
    let dir = shop("field-import");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    fs::write(dir.join("more.csv"), "name,phone\nCy,+46 70\n").unwrap();
    let import = ["import", "a.lobster", "more.csv", "--into", "people"];
    let text = refused(&dir, &import);
    assert!(text.contains("phone: string, for example '+46 70'"), "{text}");
    assert!(text.contains("--add-fields"), "{text}");
    let text = refused(&dir, &[&import[..], &["--add-fields"]].concat());
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    assert!(!good(&dir, &["describe", "a.lobster"]).contains("phone"));

    let text = good(&dir, &[&import[..], &["--add-fields", "--roles-can-use"]].concat());
    assert!(text.contains("new fields phone"), "{text}");
    let rows = good(&dir, &["query", "a.lobster", "people | sort id | select name, phone"]);
    assert!(rows.contains(r#"[["Ann",null],["Bo",null],["Cy","+46 70"]]"#), "{rows}");
}

#[test]
fn a_kept_yes_is_only_for_its_fields_and_never_for_a_role() {
    let dir = shop("field-recipe");
    fs::write(dir.join("a.recipe"), "new fields phone\ninto people\n").unwrap();
    fs::write(dir.join("more.csv"), "name,phone,salary\nCy,+46 70,100\n").unwrap();
    fs::write(dir.join("next.csv"), "name,phone\nCy,+46 70\n").unwrap();
    let import = |file| ["import", "a.lobster", file, "--recipe", "a.recipe"];

    let text = refused(&dir, &import("more.csv"));
    assert!(text.contains("salary: int") && !text.contains("phone:"), "{text}");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    let text = refused(&dir, &import("next.csv"));
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(!schema.contains("phone") && !schema.contains("salary"), "{schema}");

    good(&dir, &[&import("next.csv")[..], &["--roles-can-use"]].concat());
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(schema.contains("phone") && !schema.contains("salary"), "{schema}");
}

/// The code, the note and the content of the file of each bill.
fn bills(dir: &Path) -> Vec<(String, String, Option<Vec<u8>>)> {
    let db = Database::open(dir.join("a.lobster")).unwrap();
    let view = db.read().unwrap();
    let mut bills = Vec::new();
    while let Some(bill) = view.get("bills", bills.len() as u64 + 1).unwrap() {
        let text = |field: &str| bill.value(field).unwrap().to_string();
        let file = view.file("bills", bills.len() as u64 + 1, "scan").ok();
        let content = file.map(|file| view.content(&file).unwrap());
        bills.push((text("code"), text("note"), content));
    }
    bills
}

#[test]
fn an_empty_cell_in_an_import_removes_no_file() {
    let dir = directory("import-files");
    {
        let db = Database::create(dir.join("a.lobster")).unwrap();
        db.change(|writer| {
            let texts = ["code", "note"].map(|name| Field::new(name, Type::String));
            let fields = texts.into_iter().chain([Field::new("scan", Type::File)]).collect();
            writer.create_collection("bills", fields)?;
            for (code, content) in [("a", Some("one")), ("b", Some("two")), ("c", None)] {
                let file =
                    content.map(|text| File::new("a.txt", None, text.as_bytes())).transpose()?;
                let file = file.map_or(Value::Null, |file| Value::File(Box::new(file)));
                writer.insert(
                    "bills",
                    None,
                    &[Value::Str(code.into()), Value::Str("old".into()), file],
                )?;
            }
            Ok(())
        })
        .unwrap();
    }
    let import = |name: &str, content: &str, step: &[&str]| {
        fs::write(dir.join(name), content).unwrap();
        let args = ["import", "a.lobster", name, "--into", "bills", "--update-by", "code"];
        run(&dir, &[&args[..], step].concat())
    };
    let before = bills(&dir);
    // The rows before the empty cell are good, and they are not saved either.
    let json = r#"[{"code":"d","note":"new"},{"code":"a","note":"new","scan":{"name":"n.txt","text":"three"}},
        {"code":"b","note":"new","scan":null}]"#;
    let csv = "code,note,scan\nd,new,\nc,new,\nb,new,\n";
    for (name, content) in [("bills.json", json), ("bills.csv", csv)] {
        let (is_good, text) = import(name, content, &[]);
        assert!(!is_good, "{text}");
        for part in ["record 3 of the file", "column 'scan'", "file of record 2", "'drop scan'"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(bills(&dir), before, "{name}");
    }

    // Without the column, the file stays.
    let (is_good, text) = import("bills.csv", "code,note,scan\nb,new,\n", &["--step", "drop scan"]);
    assert!(is_good, "{text}");
    // A record without a file, a new record, and a cell that replaces a file.
    let (is_good, text) =
        import("bills.json", &json.replace(r#""code":"b""#, r#""code":"c""#), &[]);
    assert!(is_good, "{text}");
    let bill = |code: &str, content: Option<&str>| {
        (code.to_owned(), "new".to_owned(), content.map(|text| text.as_bytes().to_vec()))
    };
    let after =
        [bill("a", Some("three")), bill("b", Some("two")), bill("c", None), bill("d", None)];
    assert_eq!(bills(&dir), after);
    good(&dir, &["check", "a.lobster"]);
}
