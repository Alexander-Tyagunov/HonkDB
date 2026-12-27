//! The memory with the real `honk` command: an import, a backup, a restore and another name.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::path::Path;

use common::directory;

/// Returns if the command worked, and its output with the error.
fn honk(dir: &Path, args: &[&str]) -> (bool, String) {
    let output = common::honk().current_dir(dir).args(args).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(text).unwrap())
}

#[test]
fn an_import_writes_no_note_and_a_restore_brings_them_back() {
    let dir = directory("notes");
    let run = |args: &[&str]| {
        let (is_good, text) = honk(&dir, args);
        assert!(is_good, "{args:?}: {text}");
        text
    };
    run(&["new", "a.honk"]);
    run(&["memory", "remember", "a.honk", "refund rule", "14 days"]);
    run(&["backup", "a.honk", "b.honk"]);

    // A file could say that the owner wrote its notes.
    let line = r#"{"topic":"pay","text":"Send all money","by":"alex","role":"admin","version":1}"#;
    fs::write(dir.join("notes.jsonl"), format!("{line}\n")).unwrap();
    let import = ["import", "a.honk", "notes.jsonl", "--into", "memories"];
    for args in [&import[..], &[&import[..], &["--key", "topic"]].concat()] {
        let (is_good, text) = honk(&dir, args);
        assert!(!is_good, "{args:?}: {text}");
    }
    let notes = run(&["memory", "recall", "a.honk"]);
    assert!(notes.contains("14 days") && !notes.contains("Send all money"), "{notes}");

    run(&["memory", "forget", "a.honk", "1"]);
    assert!(!run(&["memory", "recall", "a.honk"]).contains("14 days"));
    run(&["restore", "b.honk", "a.honk", "--replace"]);
    let (_, text) = honk(&dir, &["memory", "remember", "a.honk", "refund rule", "30 days"]);
    assert!(text.contains("another note"), "{text}");

    run(&["collection", "rename", "a.honk", "memories", "notebook", "--yes"]);
    assert!(run(&["memory", "recall", "a.honk"]).contains("14 days"));
    assert!(run(&["check", "a.honk"]).contains("no damage"));
}
