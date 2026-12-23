//! Changes from many threads that share commits.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

use common::TestDb;
use lobster_core::{Check, Field, Type, Value};

fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|writer| {
            writer.create_collection("customers", vec![Field::new("name", Type::String)])?;
            let customer = Field::new("customer", Type::Link("customers".into()));
            writer.create_collection("orders", vec![customer, Field::new("n", Type::Int)])?;
            writer.insert("customers", Some(1), &[Value::Str("Ada".into())])
        })
        .unwrap();
    test
}

#[test]
fn a_failed_change_does_not_harm_the_others() {
    const THREADS: u64 = 100;
    const EACH: u64 = 20;
    let test = shop("shared");
    let db = &test.db;
    let failed = AtomicU64::new(0);
    let start = Instant::now();
    thread::scope(|scope| {
        for thread in 0..THREADS {
            let (test, failed) = (&test, &failed);
            scope.spawn(move || {
                for i in 0..EACH {
                    let n = thread * EACH + i;
                    // Every tenth change writes two orders, and the second one has a wrong link.
                    let is_wrong = n % 10 == 3;
                    let result = db.change(move |writer| {
                        let number = Value::Int(n as i64);
                        let id = writer.insert("orders", None, &[Value::Int(1), number.clone()])?;
                        if is_wrong {
                            writer.insert("orders", None, &[Value::Int(99), number])?;
                        }
                        Ok(id)
                    });
                    match result {
                        Ok(id) => {
                            assert!(!is_wrong);
                            // The change is visible as soon as the call returns.
                            let rows = test.rows(&format!("orders | where id = {id} | select n"));
                            assert_eq!(rows, format!("[[{n}]]"));
                        }
                        Err(error) => {
                            assert!(is_wrong, "{error}");
                            assert!(error.to_string().contains("customers 99"), "{error}");
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    let seconds = start.elapsed().as_secs_f64();
    println!("{} changes in {seconds:.2} s", THREADS * EACH);
    assert_eq!(failed.into_inner(), THREADS * EACH / 10);
    let result = test.query("orders | agg n = count(), s = sum(n)");
    let good: Vec<i64> = (0..(THREADS * EACH) as i64).filter(|n| n % 10 != 3).collect();
    let expected = [Value::Int(good.len() as i64), Value::Int(good.iter().sum())];
    assert_eq!(result.rows, [expected]);
    db.check().unwrap();
}

#[test]
fn a_change_that_panics_does_not_stop_later_changes() {
    let test = shop("panic");
    let db = &test.db;
    let other = db.clone();
    let result = thread::spawn(move || other.change::<()>(|_| panic!("a bug"))).join();
    assert!(result.is_err());
    let id = db.change(|writer| writer.insert("customers", None, &[Value::Str("Bo".into())]));
    assert_eq!(id.unwrap(), 2);
}

#[test]
fn a_failed_rule_does_not_harm_the_others() {
    let test = shop("shared-rules");
    let db = &test.db;
    thread::scope(|scope| {
        for thread in 0..50 {
            scope.spawn(move || {
                for i in 0..10 {
                    let add = db.change(move |writer| {
                        writer.insert("orders", None, &[Value::Int(1), Value::Int(i)])
                    });
                    add.unwrap();
                    if thread % 5 == 0 {
                        // The records above break this rule.
                        let check = Check { condition: "n < 0".into(), message: None };
                        let set = db
                            .change(move |writer| writer.set_checks("orders", vec![check.clone()]));
                        assert!(set.unwrap_err().to_string().contains("break the check"));
                    }
                }
            });
        }
    });
    assert_eq!(test.rows("orders | agg count()"), "[[500]]");
    db.check().unwrap();
}
