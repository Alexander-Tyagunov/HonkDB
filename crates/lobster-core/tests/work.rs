//! The limit for the work of one change.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::TestDb;
use lobster_core::{
    Access, Check, Computed, Error, ErrorCode, Field, History, Replace, Result, Role, Rules,
    Schedule, Trigger, Type, Writer, Zone,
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

fn change(run: impl Fn(&mut Writer<'_>) -> Result<()> + Send + Sync + 'static) -> Change {
    Arc::new(run)
}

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

/// Many small records need little work, but a list of them, or their new pages, can need much memory.
#[test]
fn a_change_of_many_small_records_stops_at_the_limit_for_the_memory() {
    const COUNT: usize = 20_000;
    let test = TestDb::new("work-memory");
    test.db
        .change(|w| {
            w.set_history(Some(History { days: None }))?;
            let types = [("name", Type::String), ("kind", Type::String), ("n", Type::Int)];
            let fields = types.map(|(name, ty)| Field::new(name, ty));
            w.create_collection("items", fields.to_vec())
        })
        .unwrap();
    test.db
        .change(|w| {
            (0..COUNT).try_for_each(|n| {
                let name = format!("{:040}", n * 7919 % COUNT);
                let item = json!({ "name": name, "kind": format!("k{}", n % 3), "n": n });
                w.insert_json("items", item.as_object().unwrap()).map(drop)
            })
        })
        .unwrap();
    let number = test.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    let kinds: Vec<_> = (0..3).map(|i| format!("k{i}")).collect();
    let pair = vec!["name".to_owned(), "n".to_owned()];
    let unique = Rules { unique: true, ..Rules::default() };
    let changes = [
        ("index", change(|w| w.create_index("items", "name"))),
        ("unique", change(move |w| w.set_rules("items", "name", unique.clone()))),
        ("together", change(move |w| w.set_unique_together("items", vec![pair.clone()]))),
        ("choices", change(move |w| w.set_choices("items", "kind", &kinds, &Replace::new()))),
        ("undo", change(move |w| w.undo(number).map(drop))),
    ];
    let schema = || test.db.read().unwrap().catalog().collections.clone();
    let before = schema();
    for (name, change) in changes {
        let limited = |max: u64, w: &mut Writer<'_>| {
            w.limit_memory(max);
            change(w)
        };
        for error in [
            test.db.change_alone(|w| limited(MIB / 2, w)).expect_err(name),
            test.db.dry_run(|_, w| limited(MIB / 2, w)).expect_err(name),
        ] {
            assert!(error.to_string().contains("of memory"), "{name}: {error}");
            assert_eq!(code(error), ErrorCode::WriteTooLarge, "{name}");
        }
        assert_eq!(schema(), before, "{name}");
        assert_eq!(test.rows("items | agg count()"), format!("[[{COUNT}]]"), "{name}");
        test.db.dry_run(|_, w| limited(64 * MIB, w)).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    // Nothing of the changes stays in the memory, so the next one has all of it.
    test.db
        .change_alone(|w| {
            w.limit_memory(MIB / 2);
            w.insert_json("items", json!({ "n": 1 }).as_object().unwrap())
        })
        .unwrap();
    test.db.check().unwrap();
}

/// These changes read all records and keep nothing of them, or they need a new index or many pages.
#[test]
fn each_other_large_change_has_the_limit_for_the_memory_too() {
    const COUNT: usize = 20_000;
    let test = TestDb::new("work-memory-others");
    let create = |w: &mut Writer<'_>| {
        w.set_history(Some(History { days: None }))?;
        let types = [("no", Type::String), ("total", Type::Decimal), ("n", Type::Int)];
        w.create_collection("items", types.map(|(name, ty)| Field::new(name, ty)).to_vec())?;
        w.create_collection("notes", vec![Field::new("text", Type::String)])?;
        for _ in 0..4 {
            w.insert_json("notes", json!({ "text": "a" }).as_object().unwrap())?;
        }
        (0..COUNT).try_for_each(|n| {
            let item = json!({ "no": format!("{:040}", n * 7919 % COUNT), "total": "1.5", "n": n });
            w.insert_json("items", item.as_object().unwrap()).map(drop)
        })
    };
    test.db.change(create).unwrap();
    // A few states fill a page, and one of them is of the first note. So its purge changes many pages.
    // A longer text would have its own pages, which a purge only gives back.
    for i in 0..200 {
        let note = json!({ "text": format!("{i:03}").repeat(250) });
        let update = move |w: &mut Writer<'_>| {
            (1..=4).try_for_each(|id| w.update_json("notes", id, note.as_object().unwrap()))
        };
        test.db.change(update).unwrap();
    }
    let check = Check { condition: "n >= 0".into(), message: None };
    let twice = Computed { name: "twice".into(), expression: "n * 2".into() };
    let small = [
        ("checks", change(move |w| w.set_checks("items", vec![check.clone()]))),
        ("computed", change(move |w| w.set_computed("items", vec![twice.clone()]))),
        ("currency", change(|w| w.set_currency("items", "total", "EUR"))),
    ];
    let limited = |max: u64, change: &Change, w: &mut Writer<'_>| {
        w.limit_memory(max);
        change(w)
    };
    for (name, change) in small {
        test.db
            .change_alone(|w| limited(MIB / 2, &change, w))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let large = [
        ("numbers", change(|w| w.set_numbers("items", "no", Some("A-{0000}")))),
        ("purge", change(|w| w.purge("notes", 1))),
    ];
    let schema = || test.db.read().unwrap().catalog().collections.clone();
    let before = schema();
    for (name, change) in large {
        for error in [
            test.db.change_alone(|w| limited(MIB / 4, &change, w)).expect_err(name),
            test.db.dry_run(|_, w| limited(MIB / 4, &change, w)).expect_err(name),
        ] {
            assert!(error.to_string().contains("of memory"), "{name}: {error}");
            assert_eq!(code(error), ErrorCode::WriteTooLarge, "{name}");
        }
        assert_eq!(schema(), before, "{name}");
        assert_eq!(test.rows("notes | agg count()"), "[[4]]", "{name}");
        test.db
            .dry_run(|_, w| limited(64 * MIB, &change, w))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    test.db.check().unwrap();
}

/// The earlier runs of a change count too, so a change that runs again gets no new time.
#[test]
fn all_runs_of_a_change_have_one_limit_for_the_time() {
    let test = TestDb::new("work-runs");
    let add = |w: &mut Writer<'_>| {
        w.create_collection("items", vec![Field::new("n", Type::Int)])?;
        (0..1000).try_for_each(|n| {
            w.insert_json("items", json!({ "n": n }).as_object().unwrap()).map(drop)
        })
    };
    test.db.change(add).unwrap();
    let index = |spent: u64| {
        test.db.dry_run(|_, w| {
            w.limit_time(Duration::from_secs(spent), Duration::from_secs(1000));
            w.create_index("items", "n")
        })
    };
    index(0).unwrap();
    index(500).unwrap();
    for spent in [1000, 1001] {
        let error = index(spent).unwrap_err();
        // The error has the limit, and not the rest of it.
        assert!(error.to_string().contains("1000s"), "{error}");
        assert_eq!(code(error), ErrorCode::WriteTooLarge);
    }
}

/// A check and a computed field use only the fields of their own record, the types of these fields and
/// the time zone. Only a change of one of these, or of the automatic numbers, reads all records again at
/// its end.
#[test]
fn the_records_are_read_again_only_when_a_formula_can_have_another_value() {
    let (test, _) = papers("work-again");
    let others = |w: &mut Writer<'_>| {
        let fields = [("name", Type::String), ("total", Type::Decimal)];
        w.create_collection("others", fields.map(|(name, ty)| Field::new(name, ty)).to_vec())
    };
    test.db.change(others).unwrap();
    let check = |text: &str| vec![Check { condition: text.into(), message: None }];
    let (positive, short) = (check("n > 0"), check("name != \"x\""));
    let twice = Computed { name: "twice".into(), expression: "n * 2".into() };
    let rule = |when: &str| format!("{when} do delete others where true");
    let trigger = Trigger { name: "clean".into(), rule: rule("on delete") };
    let schedule = Schedule { name: "clean".into(), rule: rule("every day at 09:00") };
    let role = Role { name: "some".into(), rule: "read others".into() };
    let pair = vec!["kind".to_owned(), "n".to_owned()];
    // The number is how many times a change reads all papers. An index reads them one time itself, and
    // a currency and the automatic numbers look at the values first.
    let changes = [
        ("check", 1, change(move |w| w.set_checks("papers", positive.clone()))),
        ("no check", 0, change(|w| w.set_checks("papers", Vec::new()))),
        ("computed", 1, change(move |w| w.set_computed("papers", vec![twice.clone()]))),
        ("currency", 2, change(|w| w.set_currency("papers", "total", "EUR"))),
        ("zone", 1, change(|w| w.set_zone(Zone::find("Europe/Berlin")?))),
        ("index", 1, change(|w| w.create_index("papers", "kind"))),
        ("together", 1, change(move |w| w.set_unique_together("papers", vec![pair.clone()]))),
        ("numbers", 3, change(|w| w.set_numbers("papers", "no", Some("{year}/{00}")))),
        ("trigger", 0, change(move |w| w.set_triggers("papers", vec![trigger.clone()]))),
        ("schedule", 0, change(move |w| w.set_schedules(vec![schedule.clone()]))),
        ("role", 0, change(move |w| w.set_roles(vec![role.clone()]))),
        ("history", 0, change(|w| w.set_history(Some(History { days: Some(30) })))),
        (
            "collection",
            0,
            change(|w| w.create_collection("third", vec![Field::new("n", Type::Int)])),
        ),
        ("other index", 0, change(|w| w.create_index("others", "name"))),
        ("other check", 0, change(move |w| w.set_checks("others", short.clone()))),
        ("other currency", 0, change(|w| w.set_currency("others", "total", "EUR"))),
    ];
    for (name, times, change) in changes {
        let run = |max_bytes: u64| {
            test.db.dry_run(|_, w| {
                w.limit_work(max_bytes, None);
                change(w)
            })
        };
        // All papers together have a little more than 4 MiB.
        run((4 * times + 2) * MIB).unwrap_or_else(|error| panic!("{name}: {error}"));
        if times > 0 {
            let error = run((4 * times - 2) * MIB).expect_err(name);
            assert_eq!(code(error), ErrorCode::WriteTooLarge, "{name}");
        }
    }
}

/// The schema is the same before and after this change, but one record came without the check.
#[test]
fn a_check_that_was_away_for_a_moment_looks_at_all_records() {
    let (test, _) = papers("work-moment");
    let error = test.db.change(|w| {
        let checks = w.catalog().collection("papers")?.checks.clone();
        w.set_checks("papers", Vec::new())?;
        w.update_json("papers", 3, json!({ "n": -1 }).as_object().unwrap())?;
        w.set_checks("papers", checks)
    });
    let error = error.unwrap_err().to_string();
    assert!(error.contains("break the check 'n >= 0'"), "{error}");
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
