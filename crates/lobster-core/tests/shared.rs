//! Changes from many threads that share commits.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use common::TestDb;
use lobster_core::{Check, Field, InputError, Type, Value};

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

/// A caller that reads the database after its error must find the state that caused the error.
#[test]
fn an_error_comes_after_the_commit_of_the_change_that_caused_it() {
    let test = shop("refused");
    let db = &test.db;
    let add = |name: &'static str| {
        db.change(move |writer| {
            if writer.full_record("customers", 2)?.is_some() {
                return Err(InputError::new("somebody was faster").into());
            }
            // It runs again after each error, so an early answer would come long before the commit.
            thread::sleep(Duration::from_millis(20));
            writer.insert("customers", Some(2), &[Value::Str(name.into())])
        })
    };
    for _ in 0..3 {
        let writer = db.write().unwrap();
        thread::scope(|scope| {
            // This one waits for the writer alone, and the others wait to share the next commit.
            scope.spawn(|| db.change(|_| Ok(())).unwrap());
            thread::sleep(Duration::from_millis(20));
            for name in ["Bo", "Cy", "Di"] {
                scope.spawn(move || {
                    if add(name).is_err() {
                        let snapshot = db.read().unwrap();
                        assert!(snapshot.get("customers", 2).unwrap().is_some());
                    }
                });
            }
            thread::sleep(Duration::from_millis(20));
            drop(writer);
        });
        db.change(|writer| writer.delete("customers", 2)).unwrap();
    }
}

/// The change that caused the error can fail when it runs again. Then the error was about a value
/// that nobody saves.
#[test]
fn a_refused_change_runs_again_when_the_cause_is_not_saved() {
    refused_again("refused-again", false);
}

/// The same, but the cause is not the first change of the transaction.
#[test]
fn a_refused_change_runs_again_after_a_change_that_works() {
    refused_again("refused-again-later", true);
}

fn refused_again(name: &str, has_other: bool) {
    let test = shop(name);
    let db = &test.db;
    let runs = Arc::new(AtomicUsize::new(0));
    let wait = || thread::sleep(Duration::from_millis(100));
    let writer = db.write().unwrap();
    thread::scope(|scope| {
        // This one waits for the writer alone, and the others wait to share the next commit.
        scope.spawn(|| db.change(|_| Ok(())).unwrap());
        wait();
        if has_other {
            scope.spawn(|| {
                let other = db.change(|writer| {
                    writer.insert("customers", Some(3), &[Value::Str("Di".into())])
                });
                assert_eq!(other.unwrap(), 3);
            });
            wait();
        }
        let count = runs.clone();
        scope.spawn(move || {
            let first = db.change(move |writer| {
                if count.fetch_add(1, Ordering::Relaxed) > 0 {
                    return Err(InputError::new("only the first run works").into());
                }
                writer.insert("customers", Some(2), &[Value::Str("Bo".into())])
            });
            assert!(first.unwrap_err().to_string().contains("only the first run works"));
        });
        wait();
        scope.spawn(move || {
            let second = db.change(|writer| {
                if writer.full_record("customers", 2)?.is_some() {
                    return Err(InputError::new("somebody was faster").into());
                }
                writer.insert("customers", Some(2), &[Value::Str("Cy".into())])
            });
            assert_eq!(second.unwrap(), 2);
        });
        wait();
        drop(writer);
    });
    // The second run is the one after the error of the other change.
    assert_eq!(runs.load(Ordering::Relaxed), 2);
    assert_eq!(test.rows("customers | where id = 2 | select name"), r#"[["Cy"]]"#);
    let count = if has_other { "[[1]]" } else { "[[0]]" };
    assert_eq!(test.rows("customers | where id = 3 | agg count()"), count);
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

/// Nobody can make a change run again that has its own commit.
#[test]
fn a_change_alone_runs_one_time() {
    const OTHERS: usize = 40;
    let test = shop("alone");
    let db = &test.db;
    let runs = AtomicU64::new(0);
    let everyone = Barrier::new(OTHERS + 1);
    thread::scope(|scope| {
        for i in 0..OTHERS {
            let everyone = &everyone;
            scope.spawn(move || {
                everyone.wait();
                for _ in 0..10 {
                    // Each second one fails.
                    let customer = if i % 2 == 0 { 1 } else { 99 };
                    let add = db.change(move |writer| {
                        writer.insert("orders", None, &[Value::Int(customer), Value::Int(1)])
                    });
                    assert_eq!(add.is_ok(), customer == 1);
                }
            });
        }
        everyone.wait();
        for _ in 0..10 {
            db.change_alone(|writer| {
                runs.fetch_add(1, Ordering::Relaxed);
                writer.insert("orders", None, &[Value::Int(1), Value::Int(2)])
            })
            .unwrap();
        }
    });
    assert_eq!(runs.into_inner(), 10);
    assert_eq!(test.rows("orders | where n = 2 | agg count()"), "[[10]]");
    assert_eq!(test.rows("orders | where n = 1 | agg count()"), "[[200]]");

    // An error saves nothing, and the next change does not wait.
    let wrong = db.change_alone(|writer| {
        writer.insert("orders", None, &[Value::Int(1), Value::Int(3)])?;
        writer.insert("orders", None, &[Value::Int(99), Value::Int(3)])
    });
    assert!(wrong.unwrap_err().to_string().contains("customers 99"));
    assert_eq!(test.rows("orders | where n = 3 | agg count()"), "[[0]]");
    db.change(|writer| writer.insert("orders", None, &[Value::Int(1), Value::Int(4)])).unwrap();
    db.check().unwrap();
}

/// Without a limit, each change that fails makes the slow one run again, and all callers wait.
#[test]
fn failed_changes_do_not_repeat_a_slow_one() {
    const FAILED: usize = 30;
    let test = shop("slow");
    let db = &test.db;
    let runs = Arc::new(AtomicU64::new(0));
    let everyone = Arc::new(Barrier::new(FAILED + 3));
    let start = Instant::now();
    thread::scope(|scope| {
        // It holds the right to commit until all the others are in the queue.
        let ready = everyone.clone();
        scope.spawn(move || {
            let mut is_first = true;
            db.change(move |_| {
                if std::mem::take(&mut is_first) {
                    ready.wait();
                    thread::sleep(Duration::from_millis(200));
                }
                Ok(())
            })
        });
        let (ready, count) = (everyone.clone(), runs.clone());
        scope.spawn(move || {
            ready.wait();
            let slow = db.change(move |writer| {
                count.fetch_add(1, Ordering::Relaxed);
                thread::sleep(Duration::from_millis(100));
                writer.insert("orders", None, &[Value::Int(1), Value::Int(7)])
            });
            slow.unwrap();
        });
        for _ in 0..FAILED {
            let ready = everyone.clone();
            scope.spawn(move || {
                ready.wait();
                let wrong = db.change(|writer| {
                    writer.insert("orders", None, &[Value::Int(99), Value::Int(8)])
                });
                assert!(wrong.unwrap_err().to_string().contains("customers 99"));
            });
        }
        everyone.wait();
    });
    let runs = runs.load(Ordering::Relaxed);
    println!("the slow change ran {runs} times, {:?} in all", start.elapsed());
    assert_eq!(test.rows("orders | select n"), "[[7]]");
    assert!(runs <= 2, "{runs}");
}
