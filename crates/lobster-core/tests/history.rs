//! The history of the records, undo, and records that go away for ever.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, History, RecordChange, Replace, Result, State, Type, Value, Writer};
use serde_json::{Value as Json, json};

fn add(w: &mut Writer<'_>, record: &Json) -> Result<u64> {
    w.insert_json("bills", record.as_object().unwrap())
}

fn set(w: &mut Writer<'_>, id: u64, record: &Json) -> Result<()> {
    w.update_json("bills", id, record.as_object().unwrap())
}

/// Change 1 makes the collection, and change 2 adds two bills.
fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let status = Field::new("status", "choice [draft, paid]".parse().unwrap());
            let fields = vec![Field::new("code", Type::String).unique(), status.indexed()];
            w.create_collection("bills", fields)?;
            w.set_history(Some(History { days: None }))
        })
        .unwrap();
    test.db
        .change(|w| {
            w.sign("Ada", Some("first\nbills"));
            add(w, &json!({ "code": "a", "status": "draft" }))?;
            add(w, &json!({ "code": "b", "status": "draft" }))
        })
        .unwrap();
    test
}

fn undo(test: &TestDb, number: u64) -> std::result::Result<Vec<(String, u64)>, String> {
    let result = test.db.change(move |w| w.undo(number)).map_err(|error| error.to_string());
    test.db.check().unwrap();
    result
}

fn text(state: &State) -> String {
    match state {
        State::Record(fields) => {
            fields.iter().map(|(_, value)| value.to_string()).collect::<Vec<_>>().join(" ")
        }
        other => format!("{other:?}"),
    }
}

/// The number, the state before and the state after of each change of a record.
fn story(test: &TestDb, id: u64) -> Vec<(u64, String, String)> {
    let changes = test.db.read().unwrap().record_history("bills", id, 100).unwrap();
    let line = |c: &RecordChange| (c.change.number, text(&c.before), text(&c.after));
    changes.iter().map(line).collect()
}

fn line(number: u64, before: &str, after: &str) -> (u64, String, String) {
    (number, before.into(), after.into())
}

#[test]
fn the_history_shows_who_changed_a_record_and_how() {
    let test = bills("history");
    let db = &test.db;
    db.change(|w| {
        w.sign("Bo", None);
        // Two steps of one change are one line, and a step without a difference is none.
        set(w, 1, &json!({ "code": "x" }))?;
        set(w, 1, &json!({ "code": "a", "status": "paid" }))?;
        set(w, 2, &json!({ "code": "b" }))
    })
    .unwrap();
    db.change(|w| w.delete("bills", 1)).unwrap();
    let wanted =
        [line(4, "a paid", "Absent"), line(3, "a draft", "a paid"), line(2, "Absent", "a draft")];
    assert_eq!(story(&test, 1), wanted);
    let snapshot = db.read().unwrap();
    let changes = snapshot.changes(None, 10).unwrap();
    let lines: Vec<_> =
        changes.iter().map(|c| (c.number, c.by.as_deref(), c.records, c.schema)).collect();
    let wanted = [
        (4, None, 1, false),
        (3, Some("Bo"), 1, false),
        (2, Some("Ada"), 2, false),
        (1, None, 0, true),
    ];
    assert_eq!(lines, wanted);
    assert_eq!(changes[2].reason.as_deref(), Some("first bills"));
    assert!(changes.is_sorted_by(|a, b| a.at >= b.at));
    assert_eq!(snapshot.changes(Some(3), 1).unwrap(), changes[2..3]);
    let records = snapshot.changed_records(2, 10).unwrap();
    assert_eq!(records.iter().map(|r| text(&r.after)).collect::<Vec<_>>(), ["a draft", "b draft"]);
    assert!(snapshot.change(9).unwrap_err().to_string().contains("no change 9"));
    assert!(snapshot.record_history("bills", u64::MAX, 9).unwrap().is_empty());
    db.check().unwrap();
}

#[test]
fn an_undo_takes_back_each_kind_of_change() {
    let test = bills("undo");
    let db = &test.db;
    db.change(|w| {
        set(w, 1, &json!({ "status": "paid" }))?;
        w.delete("bills", 2)?;
        add(w, &json!({ "code": "c" }))
    })
    .unwrap();
    let after = r#"[[1,"a","paid"],[3,"c",null]]"#;
    let before = r#"[[1,"a","draft"],[2,"b","draft"]]"#;
    assert_eq!(test.rows("bills"), after);
    assert_eq!(undo(&test, 3).unwrap().len(), 3);
    assert_eq!(test.rows("bills"), before);
    assert_eq!(test.rows("bills | where status = \"draft\" | select id"), "[[1],[2]]");
    assert_eq!(db.read().unwrap().change(4).unwrap().undoes, Some(3));
    // The undo of the undo.
    undo(&test, 4).unwrap();
    assert_eq!(test.rows("bills"), after);

    let error = undo(&test, 3).unwrap_err();
    assert!(error.contains("changed again in change 5"), "{error}");
    assert!(undo(&test, 1).unwrap_err().contains("only the schema"));
    assert!(undo(&test, 77).unwrap_err().contains("it has the changes 1 to 5"));
    assert_eq!(test.rows("bills"), after);
}

#[test]
fn an_undo_follows_the_rules() {
    let test = bills("undo-rules");
    let db = &test.db;
    db.change(|w| set(w, 1, &json!({ "code": "z" }))).unwrap();
    db.change(|w| add(w, &json!({ "code": "a" }))).unwrap();
    let error = undo(&test, 3).unwrap_err();
    assert!(error.contains("have the same 'code'"), "{error}");
    assert_eq!(test.rows("bills | select code"), r#"[["z"],["b"],["a"]]"#);
}

#[test]
fn a_new_name_of_a_choice_is_in_the_history() {
    let test = bills("history-choices");
    let db = &test.db;
    db.change(|w| set(w, 2, &json!({ "status": "paid" }))).unwrap();
    let names = ["open".to_owned(), "paid".to_owned()];
    let replace = Replace::from([("draft".to_owned(), Some("open".to_owned()))]);
    db.change(move |w| w.set_choices("bills", "status", &names, &replace)).unwrap();
    let wanted = [line(4, "a draft", "a open"), line(2, "Absent", "a draft")];
    assert_eq!(story(&test, 1), wanted);
    // The choice does not exist now, so the undo cannot use it.
    let error = undo(&test, 4).unwrap_err();
    assert!(error.contains("draft"), "{error}");
}

#[test]
fn a_purge_leaves_no_state_of_the_record() {
    let test = bills("purge");
    let db = &test.db;
    db.change(|w| set(w, 1, &json!({ "code": "secret" }))).unwrap();
    db.change(|w| w.purge("bills", 1)).unwrap();
    let wanted =
        [line(4, "Purged", "Absent"), line(3, "Purged", "Purged"), line(2, "Absent", "Purged")];
    let mut found = story(&test, 1);
    // Also the state before the first change is gone, though it had no data.
    assert_eq!(std::mem::replace(&mut found[2].1, "Absent".into()), "Purged");
    assert_eq!(found, wanted);
    assert!(undo(&test, 4).unwrap_err().contains("removed for ever"));
    let error = db.change(|w| w.purge("bills", 99)).unwrap_err();
    assert!(error.to_string().contains("no record 99"));
    db.check().unwrap();
}

#[test]
fn a_database_without_a_history_keeps_nothing() {
    let test = bills("no-history");
    let db = &test.db;
    db.change(|w| w.set_history(None)).unwrap();
    db.check().unwrap();
    db.change(|w| w.delete("bills", 2)).unwrap();
    assert!(undo(&test, 2).unwrap_err().contains("keeps no history"));
    assert!(db.read().unwrap().changes(None, 1).is_err());
    // A number never means two changes.
    db.change(|w| w.set_history(Some(History { days: Some(1) }))).unwrap();
    db.change(|w| set(w, 1, &json!({ "status": null }))).unwrap();
    let numbers: Vec<_> =
        db.read().unwrap().changes(None, 9).unwrap().iter().map(|c| c.number).collect();
    assert_eq!(numbers, [4, 3]);
    assert!(db.change(|w| w.set_history(Some(History { days: Some(0) }))).is_err());
    undo(&test, 4).unwrap();
    assert_eq!(test.rows("bills"), r#"[[1,"a","draft"]]"#);
}

#[test]
fn an_upgrade_and_a_backup_keep_the_history() {
    let test = bills("history-backup");
    let path = test.path("copy.lobster");
    test.db.backup(&path).unwrap();
    let copy = lobster_core::Database::open(&path).unwrap();
    copy.change(|w| w.undo(2)).unwrap();
    assert_eq!(copy.read().unwrap().changes(None, 9).unwrap().len(), 3);
    drop(copy);
    lobster_core::Database::upgrade(&path).unwrap();
    let copy = lobster_core::Database::open(&path).unwrap();
    copy.change(|w| w.undo(3)).unwrap();
    let old =
        copy.read().unwrap().get("bills", 1).unwrap().unwrap().value("code").unwrap().into_owned();
    assert_eq!(old, Value::Str("a".into()));
    copy.check().unwrap();
}
