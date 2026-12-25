//! Input that makes a function call itself: each kind has a limit, far below the stack of a thread.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{
    Access, Check, Computed, Error, Field, QueryOptions, Role, Schedule, Trigger, Type,
};
use serde_json::json;

/// The smallest stack of a thread of the server is 2 MiB, and a query there has 8 MiB.
const SMALL: usize = 1 << 20;

fn on_a_small_stack(work: impl FnOnce() + Send + 'static) {
    // To measure how much they need.
    let kib = std::env::var("LOBSTER_STACK_KIB").ok().map(|kib| kib.parse::<usize>().unwrap());
    let size = kib.map_or(SMALL, |kib| kib << 10);
    std::thread::Builder::new().stack_size(size).spawn(work).unwrap().join().unwrap();
}

/// Texts around and far above the limit, for each way to make an expression deep.
fn expressions() -> Vec<String> {
    let mut all = Vec::new();
    for n in [10, 50, 60, 63, 64, 65, 98, 99, 100, 101, 500, 999, 1001, 6000] {
        all.extend([
            format!("1{} > 0", " + 1".repeat(n)),
            format!("n{} > 0", " + n".repeat(n)),
            format!("{}n{} > 0", "(".repeat(n), ")".repeat(n)),
            format!("{}n{} > 0", "(".repeat(n), " + 1)".repeat(n)),
            format!("{}n{} > 0", "(1 + ".repeat(n), ")".repeat(n)),
            format!("{}n > 0", "not ".repeat(n)),
            format!("{}n > 0", "-".repeat(n)),
            format!("{}n{} > 0", "round(".repeat(n), ")".repeat(n)),
            format!("{}n{} > 0", "abs(".repeat(n), ")".repeat(n)),
            format!("n = 1{}", " or n = 1".repeat(n)),
            format!("n = 1{}", " and n = 1".repeat(n)),
            format!("n = 1{}", " and n = 1 or n = 2".repeat(n)),
            format!("n = 1{}", " in [true]".repeat(n)),
            format!("n in [{}1{}]", "(".repeat(n), ")".repeat(n)),
            format!("n in {}1{}", "[".repeat(n), "]".repeat(n)),
            format!("next{} = null", ".next".repeat(n)),
            format!("has({}n{})", "has(".repeat(n), ")".repeat(n)),
            format!("deep{} > 0", " + deep".repeat(n)),
            format!("{}deep{} > 0", "(".repeat(n), " + 1)".repeat(n)),
        ]);
    }
    all
}

fn rows(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let fields = vec![Field::new("n", Type::Int), Field::new("next", Type::Link("rows".into()))];
    writer.create_collection("rows", fields).unwrap();
    writer.commit().unwrap();
    // The deepest one that is permitted, so that the levels of both add up.
    let deep = Computed { name: "deep".into(), expression: format!("n{}", " + 1".repeat(99)) };
    test.db.change(move |w| w.set_computed("rows", vec![deep.clone()])).unwrap();
    for _ in 0..3 {
        let record = json!({ "n": 1 });
        test.db.change(move |w| w.insert_json("rows", record.as_object().unwrap())).unwrap();
    }
    test
}

#[test]
fn no_query_needs_much_of_the_stack() {
    on_a_small_stack(|| {
        let test = rows("deep-query");
        let mut good = 0;
        for text in expressions() {
            for query in [
                format!("rows | where {text}"),
                format!("rows | select x = {text}"),
                format!("rows | sort {text}"),
                format!("rows | group {text} | agg count(), sum(n)"),
                // After `agg`, a name is a column of the result.
                format!("rows | group next | agg n = sum(n), deep = max(deep) | where {text}"),
                format!("rows | agg n = sum(n) | select x = {text} | where x"),
            ] {
                match test.db.query(&query, &QueryOptions::default()) {
                    Ok(_) => good += 1,
                    Err(Error::Input(_)) => {}
                    Err(other) => panic!("{other}"),
                }
            }
        }
        assert!(good > 100, "{good}");
        for stage in ["where n > 0", "sort n", "select n", "take 5", "skip 0", "select n = n + 1"] {
            for n in [99, 100, 101, 2000, 6000] {
                let query = format!("rows{}", format!(" | {stage}").repeat(n));
                let _ = test.db.query(&query, &QueryOptions::default());
            }
        }
    });
}

#[test]
fn no_stored_definition_needs_much_of_the_stack() {
    on_a_small_stack(|| {
        let test = rows("deep-stored");
        let mut saved = [0; 6];
        for text in expressions() {
            let mut count = |i: usize, result: lobster_core::Result<()>| {
                saved[i] += usize::from(result.is_ok());
                // Each of them is read again with the schema, and runs with a write.
                let record = json!({ "n": 1 });
                let _ = test.db.change(move |w| {
                    let id = w.insert_json("rows", record.as_object().unwrap())?;
                    w.delete("rows", id)
                });
                let access = Access { role: "r".into(), user: "u".into() };
                if let Ok(snapshot) = test.db.read_as(Some(&access)) {
                    let _ = snapshot.query("rows | where deep > 0", &QueryOptions::default());
                }
            };
            let check = Check { condition: text.clone(), message: None };
            count(0, test.db.change(move |w| w.set_checks("rows", vec![check.clone()])));
            test.db.change(move |w| w.set_checks("rows", vec![])).unwrap();
            let deep = format!("n{}", " + 1".repeat(99));
            let computed = |name: &str, text: &str| Computed {
                name: name.into(),
                expression: text.to_owned(),
            };
            let both = vec![computed("deep", &deep), computed("other", &text)];
            let saved_both = test.db.change(move |w| {
                // The field goes away after each text, and the file keeps its name.
                w.reuse_names(&["other".to_owned()])?;
                w.set_computed("rows", both.clone())
            });
            count(1, saved_both);
            let one = vec![computed("deep", &deep)];
            test.db.change(move |w| w.set_computed("rows", one.clone())).unwrap();
            let rule = format!("on delete when {text} do update rows where {text} set n = 1");
            let trigger = Trigger { name: "t".into(), rule };
            count(2, test.db.change(move |w| w.set_triggers("rows", vec![trigger.clone()])));
            test.db.change(move |w| w.set_triggers("rows", vec![])).unwrap();
            let rule = format!("every day at 09:00 do delete rows where {text}");
            let schedule = Schedule { name: "s".into(), rule };
            count(3, test.db.change(move |w| w.set_schedules(vec![schedule.clone()])));
            test.db.change(move |w| w.set_schedules(vec![])).unwrap();
            let rule = format!("read rows where {text}; write rows where {text}");
            let role = Role { name: "r".into(), rule };
            count(4, test.db.change(move |w| w.set_roles(vec![role.clone()])));
        }
        assert!(saved[..5].iter().all(|&count| count > 20), "{saved:?}");
    });
}
