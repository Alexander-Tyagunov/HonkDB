//! Required and unique fields, and default values.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Database, Date, Field, Result, Rules, Type, Writer};
use serde_json::{Value as Json, json};

fn users(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let fields = vec![
        Field::new("email", Type::String).unique().required(),
        Field::new("plan", Type::String).default_value("free"),
        Field::new("joined", Type::Date).default_value("today()"),
        Field::new("phone", Type::Int).unique(),
    ];
    test.db.change(move |writer| writer.create_collection("users", fields.clone())).unwrap();
    test
}

fn insert(writer: &mut Writer<'_>, record: &Json) -> Result<u64> {
    writer.insert_json("users", record.as_object().unwrap())
}

fn add(db: &Database, record: Json) -> Result<u64> {
    db.change(move |writer| insert(writer, &record))
}

/// The change must fail with this text and change nothing.
fn fails<T: Send + 'static>(
    test: &TestDb,
    text: &str,
    change: impl FnMut(&mut Writer<'_>) -> Result<T> + Send + 'static,
) {
    let before = test.rows("users");
    let error = test.db.change(change).err().expect("the change must fail").to_string();
    assert!(error.contains(text), "{error}");
    assert_eq!(test.rows("users"), before);
    test.db.check().unwrap();
}

#[test]
fn a_new_record_gets_the_defaults_and_null_stays_null() {
    let test = users("defaults");
    add(&test.db, json!({ "email": "a@x" })).unwrap();
    add(&test.db, json!({ "email": "b@x", "plan": null, "joined": "2025-01-31" })).unwrap();
    let today = Date::today();
    assert_eq!(
        test.rows("users | select email, plan, joined"),
        format!(r#"[["a@x","free","{today}"],["b@x",null,"2025-01-31"]]"#)
    );
}

#[test]
fn a_required_field_needs_a_value() {
    let test = users("required");
    add(&test.db, json!({ "email": "a@x" })).unwrap();
    fails(&test, "'email' of users is required", |w| insert(w, &json!({ "plan": "pro" })));
    fails(&test, "'email' of users is required", |w| {
        w.update_json("users", 1, json!({ "email": null }).as_object().unwrap())
    });
}

#[test]
fn a_unique_value_is_in_one_record() {
    let test = users("unique");
    // Records without a phone do not conflict.
    add(&test.db, json!({ "email": "a@x" })).unwrap();
    add(&test.db, json!({ "email": "b@x" })).unwrap();
    let text = "users 1 and users 3 have the same 'email': a@x";
    fails(&test, text, |w| insert(w, &json!({ "email": "a@x" })));
    fails(&test, "users 1 and users 2 have the same 'email': a@x", |w| {
        w.update_json("users", 2, json!({ "email": "a@x" }).as_object().unwrap())
    });
    // The same transaction can also have both records.
    fails(&test, "have the same 'phone': 7", |w| {
        insert(w, &json!({ "email": "c@x", "phone": 7 }))?;
        insert(w, &json!({ "email": "d@x", "phone": 7 }))
    });
    // The value is free after a delete, and an exchange inside one transaction is possible.
    test.db.change(|w| w.delete("users", 1)).unwrap();
    add(&test.db, json!({ "email": "a@x" })).unwrap();
    test.db
        .change(|w| {
            w.update_json("users", 2, json!({ "email": "a@x" }).as_object().unwrap())?;
            w.update_json("users", 3, json!({ "email": "b@x" }).as_object().unwrap())
        })
        .unwrap();
    assert_eq!(test.rows("users | select id, email"), r#"[[2,"a@x"],[3,"b@x"]]"#);
    test.db.check().unwrap();
}

/// Many clients share one commit. Only the change with the repeated value must fail.
#[test]
fn a_conflict_fails_only_its_own_change() {
    let test = users("shared conflict");
    let saved: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..64)
            .map(|n| {
                let db = &test.db;
                scope.spawn(move || add(db, json!({ "email": format!("{}@x", n % 16) })).is_ok())
            })
            .collect();
        threads.into_iter().map(|thread| usize::from(thread.join().unwrap())).sum()
    });
    assert_eq!(saved, 16);
    assert_eq!(test.rows("users | agg count()"), "[[16]]");
    test.db.check().unwrap();
}

/// More changes than the index keeps in memory: a repeated value must be found on both sides.
#[test]
fn a_large_transaction_finds_a_repeated_value() {
    let test = users("large");
    let fill = |repeated: i64| {
        move |w: &mut Writer<'_>| {
            for n in 0..70_000 {
                let phone = if n == 69_000 { repeated } else { n };
                insert(w, &json!({ "email": format!("{n}@x"), "phone": phone }))?;
            }
            Ok(())
        }
    };
    fails(&test, "have the same 'phone': 5", fill(5));
    test.db.change(fill(-1)).unwrap();
    assert_eq!(test.rows("users | agg count()"), "[[70000]]");
}

#[test]
fn a_new_rule_first_reads_all_records() {
    let test = TestDb::new("new rule");
    test.db
        .change(|w| {
            let fields = ["email", "plan"].map(|name| Field::new(name, Type::String));
            w.create_collection("users", fields.to_vec())?;
            for n in 0..30 {
                let email = if n < 24 { json!(format!("{}@x", n % 12)) } else { json!(null) };
                insert(w, &json!({ "email": email }))?;
            }
            Ok(())
        })
        .unwrap();
    fails(&test, "6 records of users have no 'email': 25, 26, 27, 28, 29, 30", |w| {
        w.set_rules(
            "users",
            "email",
            Rules { required: true, unique: false, default: None, ..Rules::default() },
        )
    });
    fails(&test, "12 records of users repeat the 'email' of another one: 13, 23, 24, 14", |w| {
        w.set_rules(
            "users",
            "email",
            Rules { required: false, unique: true, default: None, ..Rules::default() },
        )
    });
    test.db
        .change(|w| {
            (13..=24).try_for_each(|id| w.delete("users", id))?;
            w.set_rules(
                "users",
                "email",
                Rules { required: false, unique: true, default: None, ..Rules::default() },
            )?;
            w.set_rules(
                "users",
                "plan",
                Rules {
                    required: false,
                    unique: false,
                    default: Some(json!("free")),
                    ..Rules::default()
                },
            )
        })
        .unwrap();
    fails(&test, "have the same 'email': 3@x", |w| insert(w, &json!({ "email": "3@x" })));
    let text = |test: &TestDb| {
        let snapshot = test.db.read().unwrap();
        let users = snapshot.catalog().collection("users").unwrap();
        users.fields.iter().map(|field| format!("{field}\n")).collect::<String>()
    };
    assert_eq!(text(&test), "email: string, unique\nplan: string = \"free\"\n");
    // Without the rules, the index stays.
    test.db
        .change(|w| {
            w.set_rules(
                "users",
                "email",
                Rules { required: false, unique: false, default: None, ..Rules::default() },
            )?;
            w.set_rules(
                "users",
                "plan",
                Rules {
                    required: false,
                    unique: false,
                    default: Some(Json::Null),
                    ..Rules::default()
                },
            )
        })
        .unwrap();
    assert_eq!(text(&test), "email: string, indexed\nplan: string\n");
    add(&test.db, json!({ "email": "3@x" })).unwrap();
}

#[test]
fn a_rule_that_makes_no_sense_is_an_error() {
    let test = TestDb::new("wrong rules");
    let cases = [
        (Field::new("a", Type::Date).default_value("tomorrow"), "the default of 'a'"),
        (Field::new("a", Type::Date).default_value("now()"), "the default of 'a'"),
        (Field::new("a", Type::Int).default_value("x"), "the default of 'a'"),
        (Field::new("a", Type::String).unique().default_value("x"), "cannot have a default"),
        (Field::new("a", Type::Json).unique(), "cannot have an index"),
    ];
    for (field, text) in cases {
        let result = test.db.change(move |w| w.create_collection("t", vec![field.clone()]));
        let error = result.unwrap_err().to_string();
        assert!(error.contains(text), "{error}");
    }
    // An agent must see that a word has no effect.
    assert!(
        serde_json::from_value::<Field>(json!({ "name": "a", "type": "int", "uniqe": true }))
            .is_err()
    );
}
