//! The limit for the work of one change.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::TestDb;
use lobster_core::{
    Access, Check, Computed, Error, ErrorCode, Field, History, Replace, Result, Role, Rules,
    Trigger, Type, Writer, Zone,
};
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

type Change = Arc<dyn Fn(&mut Writer<'_>) -> Result<()> + Send + Sync>;

/// Eight papers with a text of 512 KiB, and one change that touched all of them. Returns its number.
fn papers(name: &str) -> (TestDb, u64) {
    let test = TestDb::new(name);
    let add = |w: &mut Writer<'_>| {
        w.set_history(Some(History { days: None }))?;
        let types = [
            ("text", Type::String),
            ("kind", Type::String),
            ("no", Type::String),
            ("total", Type::Decimal),
            ("n", Type::Int),
        ];
        let fields = types.map(|(name, ty)| Field::new(name, ty));
        w.create_collection("papers", fields.to_vec())?;
        w.set_checks("papers", vec![Check { condition: "n >= 0".into(), message: None }])?;
        for i in 0..8 {
            let paper = json!({ "text": "x".repeat(1 << 19), "kind": format!("k{i}"), "n": i });
            w.insert_json("papers", paper.as_object().unwrap())?;
        }
        Ok(())
    };
    test.db.change(add).unwrap();
    let raise = |w: &mut Writer<'_>| {
        (1..=8).try_for_each(|id| {
            w.update_json("papers", id, json!({ "n": 10 + id }).as_object().unwrap())
        })
    };
    test.db.change(raise).unwrap();
    let number = test.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    (test, number)
}

/// The changes that read or write all papers.
fn large_changes(number: u64) -> Vec<(&'static str, Change)> {
    fn change(run: impl Fn(&mut Writer<'_>) -> Result<()> + Send + Sync + 'static) -> Change {
        Arc::new(run)
    }
    let kinds: Vec<_> = (0..8).map(|i| format!("k{i}")).collect();
    let required = Rules { required: true, ..Rules::default() };
    let unique = Rules { unique: true, ..Rules::default() };
    let check = Check { condition: "n > 0".into(), message: None };
    let twice = Computed { name: "twice".into(), expression: "n * 2".into() };
    let pair = vec!["kind".to_owned(), "n".to_owned()];
    vec![
        ("index", change(|w| w.create_index("papers", "kind"))),
        ("required", change(move |w| w.set_rules("papers", "kind", required.clone()))),
        ("unique", change(move |w| w.set_rules("papers", "kind", unique.clone()))),
        ("together", change(move |w| w.set_unique_together("papers", vec![pair.clone()]))),
        ("checks", change(move |w| w.set_checks("papers", vec![check.clone()]))),
        ("computed", change(move |w| w.set_computed("papers", vec![twice.clone()]))),
        ("numbers", change(|w| w.set_numbers("papers", "no", Some("{year}/{00}")))),
        ("currency", change(|w| w.set_currency("papers", "total", "EUR"))),
        ("choices", change(move |w| w.set_choices("papers", "kind", &kinds, &Replace::new()))),
        ("zone", change(|w| w.set_zone(Zone::find("Europe/Berlin")?))),
        ("undo", change(move |w| w.undo(number).map(drop))),
    ]
}

#[test]
fn a_change_of_all_records_stops_at_the_limit_and_saves_nothing() {
    let (test, number) = papers("work-schema");
    let schema = || test.db.read().unwrap().catalog().collections.clone();
    let (before, rows) = (schema(), test.rows("papers | select id, kind, no, total, n"));
    for (name, change) in large_changes(number) {
        let saved = Arc::clone(&change);
        let error = test.db.change(move |w| {
            w.limit_work(2 * MIB, None);
            saved(w)
        });
        assert_eq!(code(error.expect_err(name)), ErrorCode::WriteTooLarge, "{name}");
        let error = test.db.dry_run(|_, w| {
            w.limit_work(2 * MIB, None);
            change(w)
        });
        assert_eq!(code(error.expect_err(name)), ErrorCode::WriteTooLarge, "{name}, dry run");
        assert_eq!(schema(), before, "{name}");
        assert_eq!(test.rows("papers | select id, kind, no, total, n"), rows, "{name}");
        // The change is correct, and only its size was the problem.
        test.db.dry_run(|_, w| change(w)).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    test.db.check().unwrap();
}

/// A caller that does not look at the error must not save the first part of a change.
#[test]
fn a_change_that_stopped_cannot_be_saved() {
    let (test, _) = papers("work-partial");
    let mut writer = test.db.write().unwrap();
    writer.limit_work(2 * MIB, None);
    writer.create_index("papers", "kind").unwrap_err();
    writer.limit_work(u64::MAX, None);
    let error = writer.commit().unwrap_err().to_string();
    assert!(error.contains("stopped before its end"), "{error}");
    test.db.check().unwrap();
}

#[test]
fn a_flag_and_the_time_stop_a_long_change() {
    let test = TestDb::new("work-flag");
    let add = |w: &mut Writer<'_>| {
        w.create_collection("items", vec![Field::new("n", Type::Int)])?;
        (0..1000).try_for_each(|n| {
            w.insert_json("items", json!({ "n": n }).as_object().unwrap()).map(drop)
        })
    };
    test.db.change(add).unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let index = |time: Option<Duration>| {
        let flag = Arc::clone(&flag);
        test.db.dry_run(move |_, w| {
            w.stop_when(&[Arc::default(), flag]);
            w.limit_work(u64::MAX, time);
            w.create_index("items", "n")
        })
    };
    index(None).unwrap();
    index(Some(Duration::from_secs(1000))).unwrap();
    assert_eq!(code(index(Some(Duration::ZERO)).unwrap_err()), ErrorCode::WriteTooLarge);
    flag.store(true, Ordering::Relaxed);
    assert_eq!(code(index(None).unwrap_err()), ErrorCode::Canceled);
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
