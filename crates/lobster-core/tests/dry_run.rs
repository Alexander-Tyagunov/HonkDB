//! Changes that run with all rules and are then discarded.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Check, Computed, Field, Type, Value};

#[test]
fn a_dry_run_follows_all_rules_and_saves_nothing() {
    let test = TestDb::new("dry-run");
    test.db
        .change(|w| {
            let fields = vec![Field::new("net", Type::Int), Field::new("name", Type::String)];
            w.create_collection("bills", fields)?;
            let gross = Computed { name: "gross".into(), expression: "net * 2".into() };
            w.set_computed("bills", vec![gross])?;
            w.insert("bills", None, &[Value::Int(5), Value::Str("a".into())])
        })
        .unwrap();

    let gross = |record: Option<Vec<(String, Value<'static>)>>| {
        record.map(|fields| (fields[2].0.clone(), fields[2].1.clone()))
    };
    let (old, new, added) = test
        .db
        .dry_run(|before, w| {
            w.update("bills", 1, &[(0, Value::Int(7))])?;
            let added = w.insert("bills", None, &[Value::Int(1), Value::Null])?;
            assert!(before.full_record("bills", added)?.is_none());
            Ok((before.full_record("bills", 1)?, w.full_record("bills", 1)?, added))
        })
        .unwrap();
    assert_eq!(gross(old), Some(("gross".into(), Value::Int(10))));
    assert_eq!(gross(new), Some(("gross".into(), Value::Int(14))));
    assert_eq!(added, 2);
    assert_eq!(test.rows("bills"), r#"[[1,5,"a",10]]"#);

    // A rule that waits for the end of the change also fails here.
    let check = Check { condition: "net > 5".into(), message: None };
    let refused = test.db.dry_run(|_, w| w.set_checks("bills", vec![check]));
    assert!(refused.unwrap_err().to_string().contains("break the check"));
    assert_eq!(test.rows("bills"), r#"[[1,5,"a",10]]"#);
    let id = test.db.change(|w| w.insert("bills", None, &[Value::Int(1), Value::Null])).unwrap();
    assert_eq!(id, 2);
    test.db.check().unwrap();
}
