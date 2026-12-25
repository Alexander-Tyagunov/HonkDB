//! Runs `lobster field add`, and an import with a column that has no field.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Stdio;

use common::{TestDir, directory};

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
