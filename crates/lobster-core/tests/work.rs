//! The limit for the work of one change.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::time::Duration;

use common::TestDb;
use lobster_core::{Access, Error, ErrorCode, Field, History, Result, Role, Trigger, Type, Writer};
use serde_json::{Value as Json, json};

const MIB: u64 = 1 << 20;

/// One note with a text of 1 MiB, and events that link to notes.
fn notes(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let fields = vec![Field::new("text", Type::String), Field::new("n", Type::Int)];
            w.create_collection("notes", fields)?;
            w.create_collection("events", vec![Field::new("note", Type::Link("notes".into()))])?;
            let note = json!({ "text": "x".repeat(MIB as usize), "n": 0 });
            w.insert_json("notes", note.as_object().unwrap())
        })
        .unwrap();
    test
}

fn set(w: &mut Writer<'_>, n: usize) -> Result<()> {
    w.update_json("notes", 1, json!({ "n": n }).as_object().unwrap())
}

fn add_event(w: &mut Writer<'_>, event: &Json) -> Result<u64> {
    w.insert_json("events", event.as_object().unwrap())
}

fn code(error: Error) -> ErrorCode {
    match error {
        Error::Input(input) => input.code,
        other => panic!("{other}"),
    }
}

/// Changes the note until the limit of 10 MiB, and returns how many times.
fn changes_until_the_limit(test: &TestDb) -> usize {
    let mut writer = test.db.write().unwrap();
    writer.limit_work(10 * MIB, None);
    for n in 0..100 {
        if let Err(error) = writer.check_work() {
            assert!(error.to_string().contains("more than 10 MiB"), "{error}");
            assert_eq!(code(error), ErrorCode::WriteTooLarge);
            return n;
        }
        set(&mut writer, n + 1).unwrap();
    }
    panic!("there was no limit");
}

#[test]
fn reads_writes_and_the_history_count() {
    let test = notes("work-count");
    // Each change reads the note and writes it.
    assert_eq!(changes_until_the_limit(&test), 5);
    test.db.change(|w| w.set_history(Some(History { days: None }))).unwrap();
    // The first change also keeps the earlier note.
    assert_eq!(changes_until_the_limit(&test), 5);
    let mut writer = test.db.write().unwrap();
    writer.limit_work(3 * MIB, None);
    set(&mut writer, 1).unwrap();
    assert_eq!(code(writer.check_work().unwrap_err()), ErrorCode::WriteTooLarge);
    drop(writer);
    assert_eq!(test.rows("notes | select n"), "[[0]]");
}

#[test]
fn triggers_and_comparisons_count() {
    let test = notes("work-triggers");
    let rule = "on insert do update notes where id = 1 set n = n + 1".to_owned();
    let trigger = Trigger { name: "count".to_owned(), rule };
    test.db.change(move |w| w.set_triggers("events", vec![trigger.clone()])).unwrap();
    let mut writer = test.db.write().unwrap();
    writer.limit_work(MIB, None);
    add_event(&mut writer, &json!({})).unwrap();
    assert_eq!(code(writer.check_work().unwrap_err()), ErrorCode::WriteTooLarge);
    drop(writer);

    let mut writer = test.db.write().unwrap();
    writer.limit_work(MIB, None);
    assert!(writer.is_same("notes", 1, json!({ "n": 0 }).as_object().unwrap()).unwrap());
    assert_eq!(code(writer.check_work().unwrap_err()), ErrorCode::WriteTooLarge);
}

#[test]
fn many_links_to_one_large_record_stop_at_the_end() {
    let test = notes("work-links");
    let role = Role { name: "own".into(), rule: "write events; read notes".into() };
    test.db.change(move |w| w.set_roles(vec![role.clone()])).unwrap();
    let add = |count: usize| {
        test.db.change(move |w| {
            w.limit_to(&Access { role: "own".into(), user: "anna".into() })?;
            w.limit_work(10 * MIB, None);
            (0..count).try_for_each(|_| add_event(w, &json!({ "note": 1 })).map(drop))
        })
    };
    assert_eq!(code(add(100).unwrap_err()), ErrorCode::WriteTooLarge);
    assert_eq!(test.rows("events"), "[]");
    add(2).unwrap();
    assert_eq!(test.rows("events | agg count()"), "[[2]]");
}

#[test]
fn the_time_has_a_limit_and_no_limit_is_the_default() {
    let test = notes("work-time");
    let mut writer = test.db.write().unwrap();
    for n in 0..20 {
        set(&mut writer, n).unwrap();
        writer.check_work().unwrap();
    }
    writer.limit_work(u64::MAX, Some(Duration::from_secs(1000)));
    writer.check_work().unwrap();
    writer.limit_work(u64::MAX, Some(Duration::ZERO));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(code(writer.check_work().unwrap_err()), ErrorCode::WriteTooLarge);
}
