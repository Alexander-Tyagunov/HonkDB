//! Default values that come from an expression.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use honk_core::{Database, Field, Result, Rules, Type, Zone};
use serde_json::{Value as Json, json};

fn ty(text: &str) -> Type {
    text.parse().unwrap()
}

fn bills() -> Vec<Field> {
    vec![
        Field::new("issued", Type::Date).default_value("2026-01-20"),
        Field::new("due", Type::Date).default_expression("issued + 14"),
        Field::new("net", ty("money EUR")),
        Field::new("tax", ty("money EUR")).default_expression("round(net * 0.19, 2)"),
        Field::new("weight", Type::Decimal).default_expression("weekday(issued)"),
        Field::new("number", Type::String).auto("B-{0000}"),
    ]
}

fn test_db(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db.change(|writer| writer.create_collection("bills", bills())).unwrap();
    test
}

fn add(db: &Database, record: Json) -> Result<u64> {
    db.change(move |writer| writer.insert_json("bills", record.as_object().unwrap()))
}

#[test]
fn a_default_uses_the_other_fields_of_the_record() {
    let test = test_db("calculated");
    add(&test.db, json!({ "net": "10.55" })).unwrap();
    add(&test.db, json!({ "issued": "2026-12-25", "net": 1, "due": "2027-02-01" })).unwrap();
    // A null is a value that the caller chose, and an expression with a null gives null.
    add(&test.db, json!({ "net": null, "due": null })).unwrap();
    assert_eq!(
        test.rows("bills | select due, tax, weight"),
        r#"[["2026-02-03",2,2],["2027-02-01",0.19,5],[null,null,2]]"#
    );
    // The default is for a new record. A later change does not calculate it again.
    test.db
        .change(|w| w.update_json("bills", 1, json!({ "net": 5 }).as_object().unwrap()))
        .unwrap();
    assert_eq!(test.rows("bills | where id = 1 | select tax"), "[[2]]");
    test.db.check().unwrap();
}

#[test]
fn a_default_uses_the_day_in_the_time_zone() {
    let test = TestDb::new("calculated-zone");
    let zone = Zone::find("Pacific/Kiritimati").unwrap();
    test.db
        .change(move |writer| {
            writer.set_zone(zone)?;
            let due = Field::new("due", Type::Date).default_expression("add_months(today(), 1)");
            writer.create_collection("bills", vec![due])?;
            writer.insert_json("bills", &serde_json::Map::new())
        })
        .unwrap();
    let rows = test.rows("bills | where due = add_months(today(), 1) | select id");
    assert_eq!(rows, "[[1]]");
}

#[test]
fn a_wrong_expression_is_refused_before_a_record_uses_it() {
    let test = test_db("calculated-wrong");
    for (field, expression, text) in [
        ("due", "issue + 14", "did you mean 'issued'"),
        ("due", "net", "it is a money EUR, and the field is a date"),
        ("due", "due + 1", "it cannot use 'due'"),
        ("net", "tax * 2", "it cannot use 'tax'"),
        ("net", "id * 2", "it cannot use 'id'"),
        ("net", "null", "null is not a default"),
        ("due", "issued +", "the default of 'due'"),
        ("due", "issued\n+ 1", "the text of the default of 'due' is wrong"),
    ] {
        let rules = Rules { default_expression: Some(expression.into()), ..Rules::default() };
        let result = test.db.change(move |w| w.set_rules("bills", field, rules.clone()));
        let error = result.err().unwrap().to_string();
        assert!(error.contains(text), "{expression}: {error}");
    }
    let rules = Rules {
        default: Some(json!("2026-01-01")),
        default_expression: Some("today()".into()),
        ..Rules::default()
    };
    let result = test.db.change(move |w| w.set_rules("bills", "due", rules.clone()));
    assert!(result.err().unwrap().to_string().contains("two defaults"));
}

#[test]
fn a_value_that_does_not_fit_names_the_field() {
    let test = test_db("calculated-value");
    let set = |field: &'static str, expression: &str| {
        let rules = Rules { default_expression: Some(expression.into()), ..Rules::default() };
        test.db.change(move |w| w.set_rules("bills", field, rules.clone())).unwrap();
    };
    set("tax", "net * 0.19");
    let error = add(&test.db, json!({ "net": "10.55" })).err().unwrap().to_string();
    assert!(error.contains("the default of 'tax'"), "{error}");
    set("tax", "net");
    set("due", "issued + 5000000");
    let error = add(&test.db, json!({})).err().unwrap().to_string();
    assert!(error.contains("the default of 'due'"), "{error}");
    assert_eq!(test.rows("bills"), "[]");
}

#[test]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
fn a_new_type_of_a_field_must_agree_with_the_defaults() {
    let test = TestDb::new("calculated-type");
    test.db
        .change(|writer| {
            let fields = vec![
                Field::new("net", Type::Decimal),
                Field::new("name", Type::String),
                Field::new("title", Type::String).default_expression("lower(name)"),
                Field::new("copy", Type::String).default_expression("name"),
            ];
            writer.create_collection("bills", fields)
        })
        .unwrap();
    let choices = ["a".to_owned()];
    let replace = honk_core::Replace::new();
    let result = test.db.change(move |w| w.set_choices("bills", "name", &choices, &replace));
    let error = result.err().unwrap().to_string();
    assert!(error.contains("the default of 'copy'"), "{error}");
    // A program that does not know the feature must refuse the file.
    let bytes = std::fs::read(test.path("test.honk")).unwrap();
    assert!(bytes[..8192].windows(19).any(|part| part == b"default_expressions"));
}
