//! A `json` value has at most 64 lists and objects in each other, for each way to save one.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{
    Error, ErrorCode, Field, History, JsonTexts, Result, Rules, Type, Value, Writer, Zone,
};
use serde_json::{Map, Value as Json, json};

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

/// The value and the text of `data` in a request.
fn sent(text: &str) -> (Map<String, Json>, JsonTexts) {
    let data: Json = serde_json::from_str(text).unwrap();
    let record = json!({ "data": data }).as_object().unwrap().clone();
    (record, JsonTexts::from([("data".to_owned(), text.to_owned())]))
}

fn assert_refused(result: Result<()>, part: &str) {
    let Err(Error::Input(error)) = result else { panic!("{part}: {result:?}") };
    assert_eq!(error.code, ErrorCode::InvalidValue);
    let text = error.to_string();
    assert!(text.contains(part) && text.contains("field 'data'"), "{text}");
}

const LEVELS: &str = "more than 64 lists or objects";
const EXPONENT: &str = "has an exponent outside -400 to 400";

#[test]
fn an_insert_of_a_request_has_the_limits() {
    let test = notes("levels-sent-insert");
    let insert = |text: &str| {
        let (record, texts) = sent(text);
        test.db.change(move |w| w.insert_with_own("notes", &record, &[], &texts).map(drop))
    };
    assert_refused(insert(&deep(MOST + 1)), LEVELS);
    assert_refused(insert("[1e-401]"), EXPONENT);
    assert_eq!(test.rows("notes"), "[]");
    insert(&deep(MOST)).unwrap();
    insert("[1e-400]").unwrap();
    assert_eq!(test.rows("notes | select data"), format!("[[{}],[[1e-400]]]", deep(MOST)));
}

#[test]
fn an_update_of_a_request_has_the_limits() {
    let test = notes("levels-sent-update");
    test.db.change(|w| insert(w, 1)).unwrap();
    let update = |text: &str| {
        let (record, texts) = sent(text);
        test.db.change(move |w| w.update_with_own("notes", 1, &record, &[], &texts))
    };
    assert_refused(update(&deep(MOST + 1)), LEVELS);
    assert_refused(update("[1e-401]"), EXPONENT);
    assert_eq!(test.rows("notes | select data"), "[[[1]]]");
    update("[1e-400]").unwrap();
    update(&deep(MOST)).unwrap();
    assert_eq!(test.rows("notes | select data"), format!("[[{}]]", deep(MOST)));
}

#[test]
fn an_update_from_json_has_the_limit() {
    let test = notes("levels-json-update");
    test.db.change(|w| insert(w, 1)).unwrap();
    let update = |levels: usize| {
        let (record, _) = sent(&deep(levels));
        test.db.change(move |w| w.update_json("notes", 1, &record))
    };
    assert_refused(update(MOST + 1), LEVELS);
    update(MOST).unwrap();
    assert_eq!(test.rows("notes | select data"), format!("[[{}]]", deep(MOST)));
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
