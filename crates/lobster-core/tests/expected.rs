//! A write that compares the record with the values that the client read before.

#![allow(clippy::unwrap_used, clippy::panic, reason = "this is a test")]

mod common;

use common::TestDb;
use lobster_core::{Access, Computed, Error, ErrorCode, Field, Role, Type, Writer};
use serde_json::{Value as Json, json};

fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let field = |name: &str, ty: &str| Field::new(name, ty.parse::<Type>().unwrap());
    let fields = vec![
        field("owner", "string"),
        field("count", "int"),
        field("price", "decimal"),
        field("total", "money EUR"),
        field("status", "choice [open, paid]"),
        field("at", "timestamp"),
        field("visit", "appointment"),
        field("weight", "float"),
        field("extra", "json"),
        field("scan", "file"),
        field("note", "string"),
    ];
    writer.create_collection("bills", fields).unwrap();
    let double = Computed { name: "double".into(), expression: "count * 2".into() };
    writer.set_computed("bills", vec![double]).unwrap();
    for owner in ["anna", "bob"] {
        let record = json!({
            "owner": owner, "count": "7", "price": "24.50", "total": "24.5", "status": "open",
            "at": "2027-05-03T09:00:00Z", "visit": "2027-05-03T09:00[Europe/Paris]",
            "weight": 0.0, "extra": { "a": 1 },
        });
        writer.insert_json("bills", record.as_object().unwrap()).unwrap();
    }
    let rule = "write bills where owner = me()".into();
    writer.set_roles(vec![Role { name: "own".into(), rule }]).unwrap();
    writer.commit().unwrap();
    test
}

fn is_same(writer: &Writer<'_>, id: u64, expected: &Json) -> Result<bool, ErrorCode> {
    writer.is_same("bills", id, expected.as_object().unwrap()).map_err(|error| match error {
        Error::Input(input) => input.code,
        other => panic!("{other}"),
    })
}

#[test]
fn values_are_compared_exactly() {
    let test = shop("expected-values");
    let mut writer = test.db.write().unwrap();
    writer.refuse_inexact();
    let same = [
        json!({ "price": "24.5" }),
        json!({ "price": "24.500", "total": "24.50" }),
        json!({ "count": "7", "status": "open", "note": null }),
        json!({ "at": "2027-05-03T11:00:00+02:00" }),
        json!({ "visit": "2027-05-03T09:00[Europe/Paris]" }),
        json!({ "weight": -0.0 }),
    ];
    for expected in same {
        assert_eq!(is_same(&writer, 1, &expected), Ok(true), "{expected}");
    }
    let changed = [
        json!({ "price": "24.500000001" }),
        json!({ "owner": "Anna" }),
        json!({ "owner": null }),
        json!({ "note": "" }),
        json!({ "status": "paid", "count": "7" }),
        // The same moment in another zone is another appointment.
        json!({ "visit": "2027-05-03T08:00[Europe/London]" }),
    ];
    for expected in changed {
        assert_eq!(is_same(&writer, 1, &expected), Ok(false), "{expected}");
    }
    let wrong = [
        json!({ "count": "7.0" }),
        json!({ "count": "07" }),
        json!({ "count": "+7" }),
        json!({ "count": "" }),
        json!({ "price": 24.5 }),
        json!({ "total": "24.50 EUR" }),
        json!({ "status": "gone" }),
        json!({ "status": "" }),
        json!({ "double": "14" }),
        json!({ "id": "1" }),
        json!({ "extra": { "a": 1 } }),
        json!({ "scan": null }),
        // A different value does not hide an error in the next one.
        json!({ "owner": "bob", "count": "x" }),
    ];
    for expected in wrong {
        assert_eq!(is_same(&writer, 1, &expected), Err(ErrorCode::InvalidValue), "{expected}");
    }
    assert_eq!(is_same(&writer, 1, &json!({})), Err(ErrorCode::InvalidInput));
    // An unknown name comes before each problem with a value.
    let unknown = json!({ "count": "x", "nothing": 1 });
    assert_eq!(is_same(&writer, 1, &unknown), Err(ErrorCode::UnknownName));
}

#[test]
fn a_hidden_record_is_like_a_missing_one() {
    let test = shop("expected-hidden");
    let mut writer = test.db.write().unwrap();
    writer.limit_to(&Access { role: "own".into(), user: "anna".into() }).unwrap();
    assert_eq!(is_same(&writer, 1, &json!({ "count": "7" })), Ok(true));
    let requests = [
        json!({ "count": "7" }),
        json!({ "count": "8" }),
        json!({ "count": "x" }),
        json!({ "nothing": 1 }),
        json!({}),
    ];
    for expected in requests {
        for id in [2, 99] {
            assert_eq!(is_same(&writer, id, &expected), Err(ErrorCode::RecordNotFound));
        }
    }
}
