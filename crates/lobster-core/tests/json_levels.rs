//! A `json` value has at most 64 lists and objects in each other, for each way to save one.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Error, ErrorCode, Field, History, Result, Rules, Type, Value, Writer, Zone};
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

#[test]
fn a_program_that_writes_the_values_itself_has_the_limit() {
    let test = notes("levels-of-values");
    let insert = |levels: usize| {
        let data = deep(levels);
        test.db
            .change(move |w| w.insert("notes", None, &[Value::Json((&*data).into()), Value::Null]))
    };
    assert_too_deep(insert(MOST + 1).unwrap_err());
    let id = insert(MOST).unwrap();
    let data = deep(MOST + 1);
    let update =
        test.db.change(move |w| w.update("notes", id, &[(0, Value::Json((&*data).into()))]));
    assert_too_deep(update.unwrap_err());
    assert_eq!(test.rows("notes | select data"), format!("[[{}]]", deep(MOST)));
}
