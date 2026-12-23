//! Functions on dates and timestamps.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, Type};
use serde_json::json;

fn plans(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let fields = vec![
                Field::new("started", Type::Date),
                Field::new("paid", Type::Timestamp),
                Field::new("term", Type::Int),
            ];
            w.create_collection("plans", fields)?;
            for (started, paid, term) in [
                (json!("2025-01-31"), json!("2025-01-31T18:30:00Z"), json!(1)),
                (json!("2025-12-19"), json!(null), json!(3)),
                (json!(null), json!(null), json!(null)),
            ] {
                let record = json!({ "started": started, "paid": paid, "term": term });
                w.insert_json("plans", record.as_object().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
    test
}

#[test]
fn dates_have_parts_and_steps() {
    let test = plans("dates");
    for (query, rows) in [
        ("select x = add_months(started, term)", r#"[["2025-02-28"],["2026-03-19"],[null]]"#),
        ("select x = workdays(started, term)", r#"[["2025-02-03"],["2025-12-24"],[null]]"#),
        ("take 1 | select x = add_months(paid, -2)", r#"[["2024-11-30T18:30:00Z"]]"#),
        ("take 1 | select x = workdays(paid, 1)", r#"[["2025-02-03T18:30:00Z"]]"#),
        ("select x = quarter(started)", r#"[["2025-Q1"],["2025-Q4"],[null]]"#),
        (
            "select x = week(started), y = weekday(started)",
            r#"[["2025-W05",5],["2025-W51",5],[null,null]]"#,
        ),
        ("take 1 | select x = add_months(\"2024-01-31\", 1)", r#"[["2024-02-29"]]"#),
        ("where started < add_months(\"2025-01-31\", 1) | agg count()", "[[1]]"),
        (
            "where started != null | group q = quarter(started) | agg count()",
            r#"[["2025-Q1",1],["2025-Q4",1]]"#,
        ),
    ] {
        assert_eq!(test.rows(&format!("plans | {query}")), rows, "{query}");
    }
}

#[test]
fn a_wrong_call_tells_the_correct_one() {
    let test = plans("dates-wrong");
    for (query, part) in [
        ("add_months(started)", "add_months(started, 1)"),
        ("add_months(term, 1)", "add_months(started, 1)"),
        ("workdays(started, 1.5)", "workdays(due, 3)"),
        ("week(term)", "wrong arguments for week"),
        ("month(started, 1)", "wrong arguments for month"),
        ("round(term, 1, 2)", "wrong arguments for round"),
        ("weeks(started)", "did you mean 'week'?"),
        ("add_months(started, 999999)", "too large"),
    ] {
        let error = test.error(&format!("plans | select x = {query}"));
        assert!(error.contains(part), "{query}: {error}");
    }
}
