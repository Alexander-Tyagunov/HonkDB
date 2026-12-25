//! The history of the records, undo, and records that go away for ever.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{
    Error, ErrorCode, Field, History, QueryOptions, RecordChange, Replace, Result, State, Type,
    Value, Writer,
};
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
    let result = test.db.change(move |w| w.undo(number));
    test.db.check().unwrap();
    result.map(|undone| undone.records).map_err(|error| error.to_string())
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

/// A write that fits can need more memory for its undo, so the error must tell another way.
#[test]
fn an_undo_over_the_limit_saves_nothing_and_tells_what_to_do() {
    let test = bills("undo-limit");
    let error = test
        .db
        .change(|w| {
            w.limit_memory(4 << 10);
            w.undo(2)
        })
        .unwrap_err();
    let Error::Input(error) = error else { panic!("{error}") };
    assert_eq!(error.code, ErrorCode::WriteTooLarge);
    let hint = error.hint.unwrap();
    for part in ["fewer changes", "stop the server", "lobster schema apply", "lobster undo DB"] {
        assert!(hint.contains(part), "{part}: {hint}");
    }
    assert_eq!(test.rows("bills | select id"), "[[1],[2]]");
    // The command of the owner has no limit.
    assert_eq!(undo(&test, 2).unwrap().len(), 2);
    assert_eq!(test.rows("bills"), "[]");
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
    assert_eq!(story(&test, 1), wanted);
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

#[test]
fn new_records_in_a_row_are_one_entry() {
    let test = bills("runs");
    let db = &test.db;
    let pages = || db.check().unwrap().live_pages;
    let before = pages();
    // Two collections in turn, a gap in the ids, and records that change again in this change.
    db.change(|w| {
        w.create_collection("notes", vec![Field::new("n", Type::Int)])?;
        for n in 0..1000 {
            w.insert("notes", None, &[Value::Int(n)])?;
            if n % 100 == 0 {
                add(w, &json!({ "code": format!("n{n}") }))?;
            }
        }
        w.insert("notes", Some(5000), &[Value::Null])?;
        w.insert("notes", Some(3000), &[Value::Null])?;
        w.insert("notes", None, &[Value::Null])?;
        for id in [1, 5000, 3000] {
            w.update("notes", id, &[(0, Value::Int(-1))])?;
        }
        w.delete("notes", 5001)
    })
    .unwrap();
    assert!(pages() - before < 15, "{before} {}", pages());
    let snapshot = db.read().unwrap();
    assert_eq!(snapshot.change(3).unwrap().records, 1013);
    assert_eq!(snapshot.changed_records(3, 5000).unwrap().len(), 1013);
    assert_eq!(snapshot.changed_records(3, 7).unwrap().len(), 7);
    for id in [1, 500, 1000, 3000, 5000, 5001] {
        let changes = snapshot.record_history("notes", id, 9).unwrap();
        assert_eq!(changes.len(), 1, "{id}");
        assert_eq!(changes[0].before, State::Absent);
        assert_eq!(changes[0].after == State::Absent, id == 5001);
    }
    assert!(snapshot.record_history("notes", 1001, 9).unwrap().is_empty());
    db.change(|w| w.update("notes", 500, &[(0, Value::Null)])).unwrap();
    assert!(undo(&test, 3).unwrap_err().contains("notes 500 changed again in change 4"));
    undo(&test, 4).unwrap();
    // The undo of a change also is a change of the record.
    assert!(undo(&test, 3).unwrap_err().contains("in change 5"));
}

/// Change 3 pays bill 1, change 4 deletes bill 2, and change 5 adds bill 3 with two lines.
fn changed_bills(name: &str) -> TestDb {
    let test = bills(name);
    test.db.change(|w| set(w, 1, &json!({ "status": "paid" }))).unwrap();
    test.db.change(|w| w.delete("bills", 2)).unwrap();
    test.db
        .change(|w| {
            add(w, &json!({ "code": "c" }))?;
            let fields = vec![Field::new("bill", Type::Link("bills".into()))];
            w.create_collection("lines", fields)?;
            w.insert_json("lines", json!({ "bill": 3 }).as_object().unwrap())?;
            w.insert_json("lines", json!({ "bill": 1 }).as_object().unwrap())
        })
        .unwrap();
    test
}

#[test]
fn a_query_shows_the_records_of_an_earlier_time() {
    let test = changed_bills("as-of");
    let all = |time: &str| test.rows(&format!("bills {time} | select id, code, status"));
    assert_eq!(all("as of change 1"), "[]");
    assert_eq!(all("as of change 2"), r#"[[1,"a","draft"],[2,"b","draft"]]"#);
    assert_eq!(all("as of change 3"), r#"[[1,"a","paid"],[2,"b","draft"]]"#);
    assert_eq!(all("as of change 4"), r#"[[1,"a","paid"]]"#);
    assert_eq!(all("as of change 5"), all(""));
    assert_eq!(all("AS OF now()"), all(""));
    assert_eq!(all("as of today()"), all(""));

    // No index and no page has the number of these rows.
    let rows = |query: &str| test.rows(query);
    assert_eq!(rows("bills as of change 2 | agg count()"), "[[2]]");
    assert_eq!(rows(r#"bills as of change 2 | where status = "draft" | agg count()"#), "[[2]]");
    assert_eq!(rows("bills as of change 2 | group status | agg count()"), r#"[["draft",2]]"#);
    assert_eq!(rows("bills as of change 2 | where id = 2 | select code"), r#"[["b"]]"#);
    assert_eq!(rows("bills as of change 2 | sort -code | take 1 | select id"), "[[2]]");
    assert_eq!(rows("bills as of change 2 | skip 1 | select id"), "[[2]]");
    let plan = test.query("bills as of change 2").stats.plan;
    assert_eq!(plan, "scan bills as of change 2");
}

#[test]
fn an_earlier_time_includes_the_linked_records() {
    let test = changed_bills("as-of-links");
    test.db
        .change(|w| {
            set(w, 1, &json!({ "status": "draft" }))?;
            w.update_json("lines", 1, json!({ "bill": 1 }).as_object().unwrap())
        })
        .unwrap();
    let lines = |time: &str| test.rows(&format!("lines {time} | select id, bill.status"));
    assert_eq!(lines("as of change 5"), r#"[[1,null],[2,"paid"]]"#);
    assert_eq!(lines(""), r#"[[1,"draft"],[2,"draft"]]"#);
    let used = |time: &str| test.rows(&format!("bills {time} | where has(lines) | select id"));
    assert_eq!(used("as of change 5"), "[[1],[3]]");
    assert_eq!(used(""), "[[1]]");
    assert_eq!(used("as of change 4"), "[]");
}

#[test]
fn an_earlier_time_has_clear_limits() {
    let test = changed_bills("as-of-limits");
    assert!(test.error(r#"bills as of "2020-01-31""#).contains("the history begins at"));
    assert!(test.error("bills as of change 9").contains('9'));
    for wrong in ["as of code", "as of 5", "as of \"x\"", "as of null", "as of"] {
        assert!(test.error(&format!("bills {wrong}")).contains("as of today() - 7"), "{wrong}");
    }
    let options = QueryOptions { can_read_history: false, ..QueryOptions::default() };
    assert!(test.db.query("bills", &options).is_ok());
    let error = test.db.query("bills as of change 2", &options).unwrap_err().to_string();
    assert!(error.contains("cannot read earlier data"), "{error}");

    test.db.change(|w| w.purge("bills", 2)).unwrap();
    let result = test.query("bills as of change 3 | select id");
    assert!(result.stats.plan.ends_with(", records removed for ever: 1"));
    assert_eq!(test.rows("bills as of change 3 | select id"), "[[1]]");
    test.db.change(|w| w.set_history(None)).unwrap();
    assert!(test.error("bills as of change 3").contains("history"));
}
