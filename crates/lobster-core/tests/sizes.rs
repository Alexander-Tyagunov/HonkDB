//! The numbers in `docs/limits.md`: each one works, and one more gives an error.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{
    Check, Database, Error, Field, Role, Schedule, StoreError, Trigger, Type, Value, Writer,
};

/// A change that must give an error with this text.
fn refused(
    db: &Database,
    text: &str,
    change: impl FnMut(&mut Writer<'_>) -> lobster_core::Result<()> + Send + 'static,
) {
    let error = db.change(change).unwrap_err().to_string();
    assert!(error.contains(text), "{error}");
}

fn names(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|n| format!("{prefix}{n}")).collect()
}

#[test]
fn a_collection_has_1000_fields() {
    let test = TestDb::new("fields");
    let fields = |count| -> Vec<Field> {
        names("f", count).into_iter().map(|name| Field::new(name, Type::Int)).collect()
    };
    refused(&test.db, "at most 1000 fields", move |w| w.create_collection("wide", fields(1001)));
    test.db
        .change(move |w| {
            w.create_collection("wide", fields(1000))?;
            let values: Vec<_> = (0..1000).map(Value::Int).collect();
            w.insert("wide", None, &values).map(drop)
        })
        .unwrap();
    assert_eq!(test.rows("wide | select f0, f999"), "[[0,999]]");
}

#[test]
fn a_database_has_2000_collections() {
    let test = TestDb::new("collections");
    test.db
        .change(|w| {
            for name in names("c", 2000) {
                w.create_collection(&name, vec![Field::new("n", Type::Int)])?;
                w.insert(&name, None, &[Value::Int(7)])?;
            }
            Ok(())
        })
        .unwrap();
    for name in ["c0", "c1234", "c1999"] {
        assert_eq!(test.rows(&format!("{name} | select n")), "[[7]]");
    }
    test.db.check().unwrap();
}

#[test]
fn a_text_has_100_mb_and_less_in_an_index() {
    const LONG: usize = 100_000_000;
    let test = TestDb::new("text");
    let db = &test.db;
    let long = |length: usize| Value::Str("a".repeat(length).into());
    db.change(move |w| {
        let fields =
            vec![Field::new("name", Type::String).indexed(), Field::new("t", Type::String)];
        w.create_collection("texts", fields)?;
        w.insert("texts", None, &[long(980), long(LONG)]).map(drop)
    })
    .unwrap();
    let snapshot = db.read().unwrap();
    let record = snapshot.get("texts", 1).unwrap().unwrap();
    assert!(matches!(record.value("t").unwrap(), Value::Str(text) if text.len() == LONG));
    refused(db, "too long for an index", move |w| {
        w.insert("texts", None, &[long(1001), Value::Null]).map(drop)
    });
}

#[test]
fn a_database_has_512_readers() {
    let test = TestDb::new("readers");
    let mut readers: Vec<_> = (0..512).map(|_| test.db.read().unwrap()).collect();
    let error = test.db.read().map(drop).unwrap_err();
    assert!(matches!(error, Error::Store(StoreError::TooManyReaders)), "{error}");
    // Writers do not need a place.
    test.db.change(|w| w.create_collection("a", vec![Field::new("n", Type::Int)])).unwrap();
    readers.pop();
    test.db.read().unwrap();
}

#[test]
fn rules_have_a_largest_number() {
    let test = TestDb::new("rules");
    let db = &test.db;
    db.change(|w| {
        let fields = names("f", 23).into_iter().map(|name| Field::new(name, Type::Int));
        w.create_collection("a", fields.collect())
    })
    .unwrap();

    let checks = |count| -> Vec<Check> {
        let check = |n| Check { condition: format!("f0 != {n}"), message: None };
        (0..count).map(check).collect()
    };
    db.change(move |w| w.set_checks("a", checks(100))).unwrap();
    refused(db, "at most 100 checks", move |w| w.set_checks("a", checks(101)));

    let triggers = |count| -> Vec<Trigger> {
        let rule = "on delete do delete a where f0 = old.f1".to_owned();
        names("t", count).into_iter().map(|name| Trigger { name, rule: rule.clone() }).collect()
    };
    db.change(move |w| w.set_triggers("a", triggers(100))).unwrap();
    refused(db, "at most 100 triggers", move |w| w.set_triggers("a", triggers(101)));

    let schedules = |count| -> Vec<Schedule> {
        let rule = "every day at 09:00 do delete a where f0 = 1".to_owned();
        names("s", count).into_iter().map(|name| Schedule { name, rule: rule.clone() }).collect()
    };
    db.change(move |w| w.set_schedules(schedules(100))).unwrap();
    refused(db, "at most 100 scheduled", move |w| w.set_schedules(schedules(101)));

    let roles = |count| -> Vec<Role> {
        let rule = "read a".to_owned();
        names("r", count).into_iter().map(|name| Role { name, rule: rule.clone() }).collect()
    };
    db.change(move |w| w.set_roles(roles(100))).unwrap();
    refused(db, "at most 100 roles", move |w| w.set_roles(roles(101)));

    let groups = |count| -> Vec<Vec<String>> {
        (1..=count).map(|n| vec!["f0".to_owned(), format!("f{}", n), "f22".into()]).collect()
    };
    refused(db, "at most 20 unique groups", move |w| w.set_unique_together("a", groups(21)));
    // The limit comes before the work, also when all groups are the same.
    let same = vec![vec!["f0".to_owned(), "f1".to_owned()]; 100_000];
    refused(db, "at most 20 unique groups", move |w| w.set_unique_together("a", same.clone()));
    // An error does not repeat the other names, which can be long.
    let names = vec!["f0".to_owned(), "f0".to_owned(), "x".repeat(1 << 20)];
    let error = db.change(move |w| w.set_unique_together("a", vec![names.clone()])).unwrap_err();
    assert_eq!(error.to_string(), "'f0' is there twice in a group");
    db.change(move |w| w.set_unique_together("a", groups(20))).unwrap();
}
