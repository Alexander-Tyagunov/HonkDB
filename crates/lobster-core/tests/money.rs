//! Fields with amounts of one currency.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, Result};
use serde_json::{Value as Json, json};

fn add(test: &TestDb, record: Json) -> Result<u64> {
    test.db.change(move |w| w.insert_json("bills", record.as_object().unwrap()))
}

fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let field = |name: &str, ty: &str| Field::new(name, ty.parse().unwrap());
            let fields = vec![
                field("total", "money EUR").indexed(),
                field("paid", "money EUR"),
                field("dollars", "money USD"),
                field("rate", "decimal"),
            ];
            w.create_collection("bills", fields)
        })
        .unwrap();
    for (total, paid) in [("19.90", "10"), ("5", "5"), ("0.1", "0.2")] {
        let record = json!({ "total": total, "paid": paid, "dollars": 1, "rate": "1.075" });
        add(&test, record).unwrap();
    }
    test
}

#[test]
fn amounts_calculate_in_their_currency() {
    let test = bills("money");
    for (query, types, rows) in [
        (
            "agg sum(total), avg(total), max(total)",
            r#"["money EUR","decimal","money EUR"]"#,
            "[[25,8.333333333,19.9]]",
        ),
        (
            "take 1 | select x = total - paid, y = -total",
            r#"["money EUR","money EUR"]"#,
            "[[9.9,-19.9]]",
        ),
        ("take 1 | select x = round(total * rate, 2)", r#"["decimal"]"#, "[[21.39]]"),
        ("take 1 | select x = total / paid", r#"["decimal"]"#, "[[1.99]]"),
        ("where total > 4.999 | agg count()", r#"["int"]"#, "[[2]]"),
        ("where total = 5 | select total", r#"["money EUR"]"#, "[[5]]"),
        ("where total = paid | agg count()", r#"["int"]"#, "[[1]]"),
        ("sort total | select total", r#"["money EUR"]"#, "[[0.1],[5],[19.9]]"),
    ] {
        let query = format!("bills | {query}");
        assert_eq!(test.rows(&query), rows, "{query}");
        let result = test.query(&query).into_json();
        assert!(result.contains(&format!("\"types\":{types}")), "{query}: {result}");
    }
}

#[test]
fn two_currencies_never_mix() {
    let test = bills("money-mix");
    for query in
        ["select x = total + dollars", "select x = total / dollars", "where total > dollars"]
    {
        let error = test.error(&format!("bills | {query}"));
        assert!(error.contains("money EUR") && error.contains("money USD"), "{error}");
    }
    assert!(test.error("bills | select x = total * paid").contains("cannot calculate"));
}

#[test]
fn an_amount_with_too_many_digits_is_an_error() {
    let test = bills("money-digits");
    let error = add(&test, json!({ "total": "1.005" })).unwrap_err().to_string();
    assert!(error.contains("money EUR") && error.contains("at most 2 digits"), "{error}");
    assert!(add(&test, json!({ "total": 1.005 })).is_err());
    let error = "money EURO".parse::<lobster_core::Type>().unwrap_err().to_string();
    assert!(error.contains("did you mean 'EUR'?"), "{error}");
}

#[test]
fn a_decimal_field_gets_a_currency() {
    let test = bills("money-change");
    let set = |field: &'static str, code: &'static str| {
        test.db.change(move |w| w.set_currency("bills", field, code))
    };
    let error = set("rate", "EUR").unwrap_err().to_string();
    assert!(error.contains("3 records of bills have a 'rate' with more than 2 digits"), "{error}");
    assert!(set("total", "USD").is_err());
    set("rate", "KWD").unwrap();
    assert!(add(&test, json!({ "rate": "1.0001" })).is_err());
    test.db.check().unwrap();
}
