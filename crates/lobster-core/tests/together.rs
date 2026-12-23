//! Groups of fields that are unique together.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Database, Field, Replace, Writer};
use serde_json::{Value as Json, json};

fn budgets(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let field = |name: &str, ty: &str| Field::new(name, ty.parse().unwrap());
    let fields = vec![
        field("customer", "string"),
        field("month", "string"),
        field("kind", "choice [plan, real]"),
        field("notes", "json"),
    ];
    change(&test, move |w| w.create_collection("budgets", fields.clone())).unwrap();
    test
}

fn change(
    test: &TestDb,
    work: impl Fn(&mut Writer<'_>) -> lobster_core::Result<()> + Send + 'static,
) -> Result<(), String> {
    test.db.change(work).map_err(|error| error.to_string())
}

fn add(test: &TestDb, customer: &Json, month: &str, kind: &str) -> Result<(), String> {
    let record = json!({ "customer": customer, "month": month, "kind": kind });
    change(test, move |w| w.insert_json("budgets", record.as_object().unwrap()).map(drop))
}

fn set(test: &TestDb, groups: &[&[&str]]) -> Result<(), String> {
    let names = |group: &&[&str]| group.iter().map(|name| (*name).to_owned()).collect();
    let groups: Vec<Vec<String>> = groups.iter().map(names).collect();
    change(test, move |w| w.set_unique_together("budgets", groups.clone()))
}

fn update(test: &TestDb, id: u64, record: Json) -> Result<(), String> {
    change(test, move |w| w.update_json("budgets", id, record.as_object().unwrap()))
}

#[test]
fn two_records_cannot_have_the_same_values_together() {
    let test = budgets("together");
    set(&test, &[&["customer", "month"]]).unwrap();
    add(&test, &json!("ada"), "may", "plan").unwrap();
    add(&test, &json!("ada"), "june", "plan").unwrap();
    add(&test, &json!("bo"), "may", "plan").unwrap();
    let error = add(&test, &json!("ada"), "may", "real").unwrap_err();
    assert!(
        error.contains("budgets 1 and budgets 4 have the same 'customer', 'month': ada, may"),
        "{error}"
    );
    // The end of one text is not the start of the next one.
    add(&test, &json!("a"), "damay", "plan").unwrap();
    // An empty field does not conflict.
    add(&test, &Json::Null, "may", "plan").unwrap();
    add(&test, &Json::Null, "may", "plan").unwrap();

    assert!(update(&test, 2, json!({ "month": "may" })).is_err());
    update(&test, 1, json!({ "month": "july" })).unwrap();
    update(&test, 2, json!({ "month": "may" })).unwrap();
    // Two records can exchange their values in one transaction.
    change(&test, |w| {
        for (id, month) in [(1, "may"), (2, "july")] {
            w.update_json("budgets", id, json!({ "month": month }).as_object().unwrap())?;
        }
        Ok(())
    })
    .unwrap();
    change(&test, |w| w.delete("budgets", 1)).unwrap();
    add(&test, &json!("ada"), "may", "real").unwrap();
    assert_eq!(test.db.check().unwrap().index_entries, 4);
}

#[test]
fn a_group_can_come_and_go() {
    let test = budgets("together-change");
    for kind in ["plan", "real"] {
        add(&test, &json!("ada"), "may", kind).unwrap();
    }
    let error = set(&test, &[&["customer", "month"]]).unwrap_err();
    assert!(error.contains("1 records of budgets repeat the 'customer', 'month'"), "{error}");
    set(&test, &[&["customer", "month", "kind"], &["month", "kind"]]).unwrap();
    test.db.check().unwrap();
    // The second group stays, and the first one gives its place to another one.
    set(&test, &[&["month", "kind"], &["customer", "kind"]]).unwrap();
    assert_eq!(test.db.check().unwrap().index_entries, 4);
    assert!(add(&test, &json!("bo"), "may", "plan").is_err());
    set(&test, &[]).unwrap();
    assert_eq!(test.db.check().unwrap().index_entries, 0);
    add(&test, &json!("ada"), "may", "plan").unwrap();

    for (group, part) in [
        (&["customer"][..], "2 to 8 fields"),
        (&["customer", "customer"], "twice"),
        (&["customer", "notes"], "json field"),
        (&["customer", "mont"], "did you mean 'month'?"),
        (&["customer", "id"], "unknown field"),
    ] {
        let error = set(&test, &[group]).unwrap_err();
        assert!(error.contains(part), "{group:?}: {error}");
    }
}

#[test]
fn a_new_list_of_choices_keeps_the_index_correct() {
    let test = budgets("together-choices");
    set(&test, &[&["customer", "kind"]]).unwrap();
    add(&test, &json!("ada"), "may", "plan").unwrap();
    add(&test, &json!("ada"), "may", "real").unwrap();
    let list = |names: &'static [&'static str], replace: Json| {
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let replace: Replace = serde_json::from_value(replace).unwrap();
        change(&test, move |w| w.set_choices("budgets", "kind", &names, &replace))
    };
    // Another order gives other keys.
    list(&["real", "late", "plan"], json!({})).unwrap();
    test.db.check().unwrap();
    assert!(add(&test, &json!("ada"), "june", "plan").is_err());
    // One name for two choices makes two records equal.
    let error = list(&["plan"], json!({ "real": "plan", "late": "plan" })).unwrap_err();
    assert!(error.contains("budgets 1 and budgets 2 have the same"), "{error}");
    test.db.check().unwrap();
}

#[test]
fn the_texts_have_a_limit_together() {
    let test = budgets("together-long");
    set(&test, &[&["customer", "month"]]).unwrap();
    let error = add(&test, &json!("a".repeat(600)), &"b".repeat(600), "plan").unwrap_err();
    assert!(error.contains("too long together"), "{error}");
    add(&test, &json!("a".repeat(400)), &"b".repeat(400), "plan").unwrap();

    let copy = std::env::temp_dir().join(format!("lobster-together-{}", std::process::id()));
    let _ = std::fs::remove_file(&copy);
    test.db.backup(&copy).unwrap();
    assert_eq!(Database::open(&copy).unwrap().check().unwrap().index_entries, 1);
    std::fs::remove_file(&copy).unwrap();
}
