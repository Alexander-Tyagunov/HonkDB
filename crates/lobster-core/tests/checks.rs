//! Conditions that each record must follow.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Check, Database, Field, Replace, Result};
use serde_json::{Value as Json, json};

fn check(condition: &str, message: &str) -> Check {
    let message = (!message.is_empty()).then(|| message.to_owned());
    Check { condition: condition.to_owned(), message }
}

fn set(test: &TestDb, checks: &[Check]) -> std::result::Result<(), String> {
    let checks = checks.to_vec();
    let result = test.db.change(move |w| w.set_checks("bills", checks.clone()));
    result.map_err(|error| error.to_string())
}

fn add(test: &TestDb, record: Json) -> Result<u64> {
    test.db.change(move |w| w.insert_json("bills", record.as_object().unwrap()))
}

fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let field = |name: &str, ty: &str| Field::new(name, ty.parse().unwrap());
            let fields = vec![
                field("total", "money EUR"),
                field("status", "choice [draft, sent, paid]"),
                field("start", "date"),
                field("end", "date"),
                field("parent", "link bills"),
            ];
            w.create_collection("bills", fields)?;
            let first =
                json!({ "total": 5, "status": "sent", "start": "2026-01-01", "end": "2026-01-31" });
            w.insert_json("bills", first.as_object().unwrap()).map(drop)
        })
        .unwrap();
    test
}

#[test]
fn a_wrong_record_is_refused() {
    let test = bills("checks");
    let checks = [
        check("total >= 0", "the total cannot be negative"),
        check("end = null or start <= end", ""),
        check("status != \"paid\" or total > 0", ""),
    ];
    set(&test, &checks).unwrap();
    let error = add(&test, json!({ "total": -1 })).unwrap_err().to_string();
    assert!(error.contains("the total cannot be negative (the check 'total >= 0')"), "{error}");
    // A check must be true, and a comparison with null is false.
    assert!(add(&test, json!({})).is_err());
    let late = json!({ "total": 1, "start": "2026-02-01", "end": "2026-01-01" });
    assert!(add(&test, late).unwrap_err().to_string().contains("'end = null or start <= end'"));
    assert!(add(&test, json!({ "total": 0, "status": "paid" })).is_err());
    add(&test, json!({ "total": 0 })).unwrap();
    let change =
        |json: Json| test.db.change(move |w| w.update_json("bills", 1, json.as_object().unwrap()));
    assert!(change(json!({ "total": "-0.01" })).is_err());
    change(json!({ "total": 3 })).unwrap();
    assert_eq!(test.rows("bills | sort id | select total"), "[[3],[0]]");
    test.db.check().unwrap();
}

#[test]
fn a_check_uses_only_its_record() {
    let test = bills("checks-scope");
    for (condition, part) in [
        ("parent.total > 1", "cannot use another record"),
        ("has(bills)", "cannot use another record"),
        ("start <= today()", "cannot use today()"),
        ("total", "not a condition"),
        ("totl > 1", "did you mean 'total'?"),
        ("status = \"payed\"", "did you mean 'paid'?"),
        ("total > 1 | take 1", "the end of the condition"),
        ("total > \n1", "one line"),
        ("", "expected"),
    ] {
        let error = set(&test, &[check(condition, "")]).unwrap_err();
        assert!(error.contains(part), "{condition}: {error}");
    }
    assert!(set(&test, &[check("total > 1", "a\nb")]).is_err());
}

#[test]
fn old_records_and_new_schemas_follow_the_checks() {
    let test = bills("checks-schema");
    let error = set(&test, &[check("total > 5", "")]).unwrap_err();
    assert!(error.contains("1 records of bills break the check 'total > 5': 1"), "{error}");
    assert!(test.db.read().unwrap().catalog().collection("bills").unwrap().checks.is_empty());

    set(&test, &[check("status < \"paid\"", "")]).unwrap();
    let list = |names: &'static [&'static str], replace: Json| {
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let replace: Replace = serde_json::from_value(replace).unwrap();
        test.db.change(move |w| w.set_choices("bills", "status", &names, &replace))
    };
    // With this order, record 1 breaks the check. Without `paid`, the check has no meaning.
    assert!(list(&["paid", "draft", "sent"], json!({})).is_err());
    let error = list(&["draft", "sent"], json!({ "paid": "sent" })).unwrap_err().to_string();
    assert!(error.contains("the check 'status < \"paid\"' of bills"), "{error}");
    list(&["sent", "draft", "paid"], json!({})).unwrap();
    assert!(add(&test, json!({ "status": "paid" })).is_err());

    // The checks stay in the file.
    let copy = std::env::temp_dir().join(format!("lobster-checks-{}", std::process::id()));
    let _ = std::fs::remove_file(&copy);
    test.db.backup(&copy).unwrap();
    let db = Database::open(&copy).unwrap();
    assert_eq!(
        db.read().unwrap().catalog().collections[0].checks,
        [check("status < \"paid\"", "")]
    );
    drop(db);
    std::fs::remove_file(&copy).unwrap();
}
