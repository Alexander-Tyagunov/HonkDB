//! The limits for the changes of one request.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use honk_core::{Access, Value};
use serde_json::json;

use super::*;
use crate::test_dir::TestDir;

fn items() -> (Database, TestDir) {
    let dir = TestDir::new("changes");
    let db = Database::create(dir.join("a.honk")).unwrap();
    db.change(|writer| {
        writer.create_collection("items", vec![Field::new("name", Type::String)])?;
        (0..5_000).try_for_each(|n| {
            let item = json!({ "name": format!("item {n}") });
            writer.insert_json("items", item.as_object().unwrap()).map(drop)
        })
    })
    .unwrap();
    (db, dir)
}

fn author() -> Author {
    Author {
        name: "test".into(),
        is_owner: true,
        can_set_rules: true,
        sight: Sight::ALL,
        stops: Vec::new(),
        has_rights: None,
    }
}

fn parse(changes: &Json) -> Changes {
    serde_json::from_value(json!({ "changes": changes })).unwrap()
}

fn index() -> Changes {
    parse(&json!([{ "op": "create_index", "collection": "items", "field": "name" }]))
}

fn insert() -> Changes {
    parse(&json!([{ "op": "insert", "collection": "items", "record": { "name": "new" } }]))
}

fn assert_too_large(result: Result<String>) {
    let Err(Error::Input(error)) = result else { panic!("{result:?}") };
    assert_eq!(error.code, ErrorCode::WriteTooLarge, "{error}");
}

#[test]
fn all_runs_together_have_one_limit_for_the_time() {
    let (db, _dir) = items();
    for changes in [index(), insert()] {
        // Its first run took all of the time.
        changes.spent.set(MAX_TIME + Duration::from_secs(1));
        assert_too_large(changes.save(&db, author()));
    }
    let changes = insert();
    for _ in 0..2 {
        changes.count_time(|| std::thread::sleep(Duration::from_millis(20)));
    }
    let spent = changes.spent.get();
    assert!(spent >= Duration::from_millis(40), "{spent:?}");
    changes.save(&db, author()).unwrap();
    // The owner has no limit at the command line.
    let changes = index().without_limits();
    changes.spent.set(2 * MAX_TIME);
    changes.save(&db, author()).unwrap();
}

#[test]
fn a_change_of_the_schema_has_a_limit_for_its_memory() {
    let (db, _dir) = items();
    assert_too_large(index().with_memory(50 << 10).save(&db, author()));
    let mut dry = index().with_memory(50 << 10);
    dry.dry_run = true;
    assert_too_large(dry.save(&db, author()));
    // Other changes have the limits for the size and the work of a request.
    insert().with_memory(0).save(&db, author()).unwrap();
    index().with_memory(8 << 20).save(&db, author()).unwrap();
}

/// Only a saved purge has it, because a dry run removes nothing.
#[test]
fn the_answer_to_a_purge_tells_the_next_steps() {
    let (db, _dir) = items();
    let save = |change: Json, dry_run: bool| -> Json {
        let mut changes = parse(&json!([change]));
        changes.dry_run = dry_run;
        serde_json::from_str(&changes.save(&db, author()).unwrap()).unwrap()
    };
    let delete = json!({ "op": "delete", "collection": "items", "id": "1" });
    let purge = json!({ "op": "purge", "collection": "items", "id": "2" });
    assert_eq!(save(json!({ "op": "keep_history" }), false).get("note"), None);
    assert_eq!(save(delete, false).get("note"), None);
    assert_eq!(save(purge.clone(), true).get("note"), None);
    for change in [purge, json!({ "op": "remove_history" })] {
        assert_eq!(save(change, false)["note"], json!(AFTER_PURGE));
    }
    // A backup from before the upgrade is not enough, so the order counts.
    let steps = [
        "honk upgrade",
        "new backup",
        "honk check",
        "delete all older copies",
        ".before-upgrade",
        "keep a damaged file",
        ".before-restore",
        "newer data",
    ];
    let places = steps.map(|step| AFTER_PURGE.find(step).unwrap());
    assert!(places.is_sorted(), "{AFTER_PURGE}");
}

/// Each of these can read all records, so it has a commit of its own.
#[test]
fn only_changes_of_records_share_a_commit() {
    let changes = [
        json!({ "op": "create_collection", "collection": "a", "fields": [] }),
        json!({ "op": "add_fields", "collection": "a", "fields": [] }),
        json!({ "op": "rename_field", "collection": "a", "field": "b", "to": "c" }),
        json!({ "op": "rename_collection", "collection": "a", "to": "b" }),
        json!({ "op": "create_index", "collection": "a", "field": "b" }),
        json!({ "op": "set_rules", "collection": "a", "field": "b" }),
        json!({ "op": "set_computed", "collection": "a", "computed": [] }),
        json!({ "op": "set_unique_together", "collection": "a", "unique_together": [] }),
        json!({ "op": "set_checks", "collection": "a", "checks": [] }),
        json!({ "op": "set_triggers", "collection": "a", "triggers": [] }),
        json!({ "op": "set_schedules", "schedules": [] }),
        json!({ "op": "set_roles", "roles": [] }),
        json!({ "op": "set_numbers", "collection": "a", "field": "b" }),
        json!({ "op": "set_currency", "collection": "a", "field": "b", "currency": "EUR" }),
        json!({ "op": "set_choices", "collection": "a", "field": "b", "choices": [] }),
        json!({ "op": "run", "action": "delete a where true" }),
        json!({ "op": "run_schedule", "name": "a" }),
        json!({ "op": "set_trigger", "collection": "a", "name": "a", "rule": "b" }),
        json!({ "op": "set_schedule", "name": "a", "rule": null }),
        json!({ "op": "set_role", "name": "a", "rule": null, "expected": "read a" }),
        json!({ "op": "undo", "change": 1 }),
        json!({ "op": "purge", "collection": "a", "id": "1" }),
        json!({ "op": "set_time_zone", "zone": "UTC" }),
        json!({ "op": "keep_history" }),
        json!({ "op": "remove_history" }),
    ];
    let record = json!({ "op": "delete", "collection": "a", "id": "1" });
    for change in changes {
        // One of them is enough.
        assert!(parse(&json!([record, change])).needs_turn(), "{change}");
    }
    assert!(!parse(&json!([record])).needs_turn());
    assert!(!insert().needs_turn());
}

fn notes(count: usize, text: &str) -> Changes {
    let note = |n| json!({ "op": "remember", "topic": format!("n{n}"), "text": text });
    parse(&(0..count).map(note).collect())
}

/// The models of all notes.
fn models(db: &Database) -> Vec<String> {
    let found = db.query("memories | sort id | select model", &Default::default()).unwrap();
    found.rows.iter().map(|row| format!("{:?}", row[0])).collect()
}

#[test]
fn a_note_gets_a_vector_before_the_writer() {
    let (db, _dir) = items();
    // The first note makes the memory.
    notes(1, "We refund an order for 30 days.").save(&db, author()).unwrap();
    let own = json!({ "model": "own", "values": [1.0, 0.5] });
    let own = json!([{ "op": "remember", "topic": "own", "text": "x", "vector": own }]);
    parse(&own).save(&db, author()).unwrap();
    let russian = json!([{ "op": "remember", "topic": "оплата", "text": "Клиент платит поздно." }]);
    parse(&russian).save(&db, author()).unwrap();
    let small = format!("{:?}", Value::Str(honk_meaning::MODEL.into()));
    assert_eq!(models(&db), [small, format!("{:?}", Value::Str("own".into())), "Null".to_owned()]);
}

#[test]
fn a_request_has_a_limit_for_the_notes_that_need_a_vector() {
    let (db, _dir) = items();
    let started = Instant::now();
    assert_too_large(notes(21, &"word ".repeat(500)).save(&db, author()));
    // It counts before the first calculation.
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(db.read().unwrap().memory().is_none());
    // Without the right to write notes, a client gets no work done.
    let access = Some(Access { role: "guest".into(), user: "g".into() });
    let sight = Sight { access, ..Sight::ALL };
    db.change(|writer| {
        writer.create_memory(None)?;
        writer.set_roles(vec![Role { name: "guest".into(), rule: "read items, memories".into() }])
    })
    .unwrap();
    let guest = Author { is_owner: false, sight, ..author() };
    let started = Instant::now();
    let Err(Error::Input(error)) = notes(21, &"word ".repeat(500)).save(&db, guest) else {
        panic!("a guest cannot write")
    };
    assert_eq!(error.code, ErrorCode::NotAllowed, "{error}");
    assert!(started.elapsed() < Duration::from_millis(500));
    // A client that goes away stops the work.
    let stops = vec![Arc::new(AtomicBool::new(true))];
    let started = Instant::now();
    let gone = Author { stops, ..author() };
    assert!(notes(20, &"word ".repeat(500)).save(&db, gone).is_err());
    assert!(started.elapsed() < Duration::from_secs(1) && models(&db).is_empty());
}

#[test]
fn a_client_cannot_use_the_name_of_the_own_model() {
    let vector = json!({ "model": honk_meaning::MODEL, "values": [1.0, 0.5] });
    let note = json!([{ "op": "remember", "topic": "a", "text": "x", "vector": vector }]);
    let error = serde_json::from_value::<Changes>(json!({ "changes": note })).err().unwrap();
    assert!(error.to_string().contains("is the model of HonkDB"), "{error}");
}
