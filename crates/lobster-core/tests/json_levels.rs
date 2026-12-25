//! A `json` value has at most 64 lists and objects in each other, for each way to save one.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{
    Error, ErrorCode, Field, History, Result, Rules, Trigger, Type, Value, Writer, Zone,
};
use serde_json::{Value as Json, json};

const MOST: usize = 64;

fn deep(levels: usize) -> String {
    format!("{}1{}", "[".repeat(levels), "]".repeat(levels))
}

fn notes(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            w.set_history(Some(History { days: None }))?;
            for name in ["notes", "copies"] {
                let fields = vec![Field::new("data", Type::Json), Field::new("n", Type::Int)];
                w.create_collection(name, fields)?;
            }
            Ok(())
        })
        .unwrap();
    test
}

fn insert(w: &mut Writer<'_>, data: usize) -> Result<u64> {
    let data: Json = serde_json::from_str(&deep(data)).unwrap();
    w.insert_json("notes", json!({ "data": data }).as_object().unwrap())
}

fn assert_too_deep(error: Error) {
    let Error::Input(error) = error else { panic!("{error}") };
    assert!(error.to_string().contains("more than 64 lists or objects"), "{error}");
    assert_eq!(error.code, ErrorCode::InvalidValue);
}

#[test]
fn records_texts_and_defaults_have_the_limit() {
    let test = notes("levels");
    test.db.change(|w| insert(w, MOST)).unwrap();
    assert_too_deep(test.db.change(|w| insert(w, MOST + 1)).unwrap_err());

    assert!(Value::from_text(&deep(MOST), &Type::Json, Zone::UTC).is_ok());
    let error = Value::from_text(&deep(MOST + 1), &Type::Json, Zone::UTC).unwrap_err();
    assert_too_deep(error.into());

    let set = |levels: usize| {
        let default = serde_json::from_str(&deep(levels)).ok();
        let rules = Rules { default, ..Rules::default() };
        test.db.change(move |w| w.set_rules("notes", "data", rules.clone()))
    };
    assert_too_deep(set(MOST + 1).unwrap_err());
    set(MOST).unwrap();
    test.db.change(|w| w.insert_json("notes", json!({ "n": 1 }).as_object().unwrap())).unwrap();
    assert_eq!(test.rows("notes | where n = 1 | select data"), format!("[[{}]]", deep(MOST)));
}

/// A program that uses the library can write such a value itself, as an earlier version did.
#[test]
fn an_old_value_stays_but_no_trigger_copies_it() {
    let test = notes("old-levels");
    let old = deep(100);
    let data = old.clone();
    let id = test
        .db
        .change(move |w| w.insert("notes", None, &[Value::Json(data.as_str().into()), Value::Null]))
        .unwrap();
    let rule = "on update do insert copies { data: data }".to_owned();
    let trigger = Trigger { name: "copy".into(), rule };
    test.db.change(move |w| w.set_triggers("notes", vec![trigger.clone()])).unwrap();
    let set = |n: i64| {
        let change = json!({ "n": n });
        test.db.change(move |w| w.update_json("notes", id, change.as_object().unwrap()))
    };
    let error = set(1).unwrap_err().to_string();
    assert!(error.contains("more than 64 lists or objects"), "{error}");
    assert_eq!(test.rows("copies"), "[]");

    // Without the trigger, all else goes on: a change, a delete and an undo of it.
    test.db.change(|w| w.set_triggers("notes", Vec::new())).unwrap();
    set(2).unwrap();
    test.db.change(move |w| w.delete("notes", id)).unwrap();
    let number = test.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    test.db.change(move |w| w.undo(number)).unwrap();
    assert_eq!(test.rows("notes | select data, n"), format!("[[{old},2]]"));
    test.db.check().unwrap();
}
