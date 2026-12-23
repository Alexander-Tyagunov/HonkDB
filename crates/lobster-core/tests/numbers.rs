//! Automatic numbers without gaps.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::thread;

use common::TestDb;
use lobster_core::{Date, Field, Result, Rules, Type, Value, Writer};
use serde_json::{Value as Json, json};

fn insert(writer: &mut Writer<'_>, record: &Json) -> Result<u64> {
    writer.insert_json("bills", record.as_object().unwrap())
}

fn year() -> i32 {
    Date::today().parts().0
}

fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let number = Field::new("number", Type::String).auto("INV-{year}-{0000}");
            w.create_collection("bills", vec![number, Field::new("total", Type::Int).required()])
        })
        .unwrap();
    test
}

fn message<T: std::fmt::Debug>(result: Result<T>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn clients_that_fail_leave_no_gap() {
    let test = bills("numbers");
    // A third of the changes fail, at different places. They share commits with good ones.
    thread::scope(|scope| {
        for client in 0..8 {
            let db = &test.db;
            scope.spawn(move || {
                for n in 0..30 {
                    let result = db.change(move |w| {
                        insert(w, &json!({ "total": n }))?;
                        match (client + n) % 6 {
                            0 => insert(w, &json!({})),
                            1 => {
                                w.update_json("bills", 999_999, &serde_json::Map::new()).map(|()| 0)
                            }
                            _ => Ok(0),
                        }
                    });
                    assert_eq!(result.is_err(), (client + n) % 6 < 2);
                }
            });
        }
    });
    let rows = test.query("bills | sort id | select number").rows;
    assert_eq!(rows.len(), 160);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row[0], Value::Str(format!("INV-{}-{:04}", year(), i + 1).into()));
    }
    test.db.check().unwrap();
}

#[test]
fn a_record_that_is_not_valid_takes_no_number() {
    let test = bills("numbers-invalid");
    let mut writer = test.db.write().unwrap();
    insert(&mut writer, &json!({ "total": 1 })).unwrap();
    assert!(message(insert(&mut writer, &json!({}))).contains("total"));
    insert(&mut writer, &json!({ "total": 2 })).unwrap();
    writer.commit().unwrap();
    // The next transaction goes on, and a transaction without a commit changes nothing.
    insert(&mut test.db.write().unwrap(), &json!({ "total": 3 })).unwrap();
    test.db.change(|w| insert(w, &json!({ "total": 3 }))).unwrap();
    let y = year();
    let wanted = format!(r#"[["INV-{y}-0001"],["INV-{y}-0002"],["INV-{y}-0003"]]"#);
    assert_eq!(test.rows("bills | sort id | select number"), wanted);
}

#[test]
fn a_number_cannot_be_written_changed_or_deleted() {
    let test = bills("numbers-fixed");
    test.db.change(|w| insert(w, &json!({ "total": 1 }))).unwrap();
    let written = test.db.change(|w| insert(w, &json!({ "total": 1, "number": "x" })));
    assert!(message(written).contains("'number' gets its number automatically"));
    let changed = test.db.change(|w| w.update("bills", 1, &[(0, Value::Null)]));
    assert!(message(changed).contains("the number in 'number' cannot change"));
    assert!(message(test.db.change(|w| w.delete("bills", 1))).contains("cannot be deleted"));
    // The same number again is not a change: a form sends all fields.
    let same = format!("INV-{}-0001", year());
    let update = move |w: &mut Writer<'_>| {
        w.update("bills", 1, &[(0, Value::Str(same.clone().into())), (1, Value::Int(5))])
    };
    test.db.change(update).unwrap();
    assert_eq!(test.rows("bills | select total"), "[[5]]");
}

#[test]
fn numbers_go_on_after_the_records_of_an_earlier_program() {
    let test = TestDb::new("numbers-existing");
    let y = year();
    test.db
        .change(move |w| {
            let fields = vec![Field::new("number", Type::String), Field::new("total", Type::Int)];
            w.create_collection("bills", fields)?;
            for number in [json!(format!("R{y}/7")), json!("R2001/90"), json!("old 3"), Json::Null]
            {
                insert(w, &json!({ "number": number }))?;
            }
            Ok(())
        })
        .unwrap();
    test.db.change(|w| w.set_numbers("bills", "number", Some("R{year}/{0}"))).unwrap();
    let id = test.db.change(|w| insert(w, &json!({}))).unwrap();
    assert_eq!(
        test.rows(&format!("bills | where id = {id} | select number")),
        format!(r#"[["R{y}/8"]]"#)
    );
    let text = test.db.read().unwrap().catalog().collection("bills").unwrap().fields[0].to_string();
    assert_eq!(text, "number: auto \"R{year}/{0}\", unique");
    test.db.check().unwrap();

    // Two records with the same number stop the change.
    test.db.change(|w| w.set_numbers("bills", "number", None)).unwrap();
    test.db
        .change(|w| {
            w.set_rules(
                "bills",
                "number",
                Rules { required: false, unique: false, default: None, ..Rules::default() },
            )
        })
        .unwrap();
    test.db.change(|w| insert(w, &json!({ "number": "old 3" }))).unwrap();
    let result = test.db.change(|w| w.set_numbers("bills", "number", Some("{0}")));
    assert!(message(result).contains("repeat the 'number'"));
    assert!(
        message(test.db.change(|w| w.set_numbers("bills", "total", Some("{0}"))))
            .contains("is a int")
    );
    test.db.check().unwrap();
}
