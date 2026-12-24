//! A float keeps all its bits on its way into the database, out of it and into a query.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, Params, QueryOptions, Type, Value, Zone};
use serde_json::{Map, Value as Json};

/// Other programs found errors with these.
const KNOWN: [&str; 6] = [
    "0.19688968915087834",
    "0.9452706955539223",
    "1.7e308",
    "1.7976931348623157e308",
    "2.2250738585072014e-308",
    "5e-324",
];

/// Random bits. The start is fixed, so each run has the same ones.
fn random() -> impl Iterator<Item = u64> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    std::iter::repeat_with(move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    })
}

fn object(text: &str) -> Map<String, Json> {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{text:.200}: {error}"))
}

fn float(value: &Value<'_>) -> f64 {
    if let Value::Float(v) = value { *v } else { panic!("{value} is not a float") }
}

fn ids(test: &TestDb, query: &str, params: Params) -> Vec<Value<'static>> {
    let options = QueryOptions { params, ..QueryOptions::default() };
    let rows = test.db.query(query, &options).unwrap_or_else(|e| panic!("{query}: {e}")).rows;
    rows.into_iter().flatten().collect()
}

#[test]
fn a_float_is_the_same_in_a_record_a_parameter_and_an_expected_value() {
    let known = KNOWN.map(|text| text.parse().unwrap());
    // Most random bits are a very large or a very small number, so there are usual ones too.
    let any = random().map(f64::from_bits).filter(|v| v.is_finite()).take(250);
    let usual = random().map(|bits| (bits >> 11) as f64 / (1_u64 << 53) as f64).take(250);
    let values: Vec<f64> = known.into_iter().chain(any).chain(usual).collect();

    let test = TestDb::new("floats");
    let mut w = test.db.write().unwrap();
    let fields = vec![Field::new("n", Type::Float), Field::new("key", Type::Float).indexed()];
    w.create_collection("parts", fields).unwrap();
    for v in &values {
        // With an exponent, and with all digits as in an answer.
        w.insert_json("parts", &object(&format!(r#"{{"n":{v:e},"key":{v}}}"#))).unwrap();
    }
    w.commit().unwrap();

    let options = QueryOptions { max_rows: values.len(), ..QueryOptions::default() };
    let rows = test.db.query("parts | sort id | select n, key", &options).unwrap().rows;
    assert_eq!(rows.len(), values.len());
    let writer = test.db.write().unwrap();
    for (i, (v, row)) in values.iter().zip(&rows).enumerate() {
        for value in row {
            assert_eq!(float(value).to_bits(), v.to_bits(), "{v:e} came back as {value}");
        }
        let id = i + 1;
        let mut shown = String::new();
        row[0].write_json(&mut shown);
        let expected = object(&format!(r#"{{"n":{shown},"key":{shown}}}"#));
        assert!(writer.is_same("parts", id as u64, &expected).unwrap(), "{v:e}");
        for field in ["n", "key"] {
            let params = object(&format!(r#"{{"v":{{"type":"float","value":{shown}}}}}"#));
            let params = Params::from_json(&params, Zone::UTC).unwrap();
            let query = format!("parts | where {field} = $v | select id");
            assert_eq!(ids(&test, &query, params), [Value::Int(id as i64)], "{field} = {v:e}");
        }
    }
}

#[test]
fn a_query_can_have_a_number_with_an_exponent() {
    let test = TestDb::new("floats-exponent");
    let mut w = test.db.write().unwrap();
    w.create_collection("parts", vec![Field::new("n", Type::Float)]).unwrap();
    for text in ["1.7976931348623157e308", "5e-324", "1500", "-0.0025"] {
        w.insert_json("parts", &object(&format!(r#"{{"n":{text}}}"#))).unwrap();
    }
    w.commit().unwrap();
    for (number, id) in [
        ("1.7976931348623157e308", 1),
        ("5e-324", 2),
        ("1.5e3", 3),
        ("15E+2", 3),
        ("1_500e0", 3),
        ("-2.5e-3", 4),
    ] {
        let query = format!("parts | where n = {number} | select id");
        assert_eq!(ids(&test, &query, Params::default()), [Value::Int(id)], "{number}");
    }
    // The digits of an answer need a point here.
    let digits = format!("{}", f64::MAX);
    let query = format!("parts | where n = {digits}.0 | select id");
    assert_eq!(ids(&test, &query, Params::default()), [Value::Int(1)]);
    for number in [digits.as_str(), "1e309", &format!("{digits}0.5")] {
        let error = test.error(&format!("parts | where n = {number}"));
        assert!(error.contains("is too large"), "{number}: {error}");
    }
    for wrong in ["n = 1e", "n = 1e+", "n = 1ex", "n = 1e5x"] {
        test.error(&format!("parts | where {wrong}"));
    }
    test.error("parts | take 1e1");
}

/// A number in the text of a query is a decimal first. From about nine million, that has more
/// digits than a float.
#[test]
fn a_number_in_a_query_becomes_the_nearest_float() {
    let mut texts = vec!["9007199.254740993".to_owned(), "12345678.123456789".to_owned()];
    texts.extend(random().take(500).map(|bits| {
        let (whole, fraction) = (9_000_000 + (bits >> 18), bits % 1_000_000);
        format!("{whole}.{fraction:06}")
    }));
    let test = TestDb::new("floats-in-a-query");
    let mut w = test.db.write().unwrap();
    w.create_collection("parts", vec![Field::new("n", Type::Float)]).unwrap();
    for text in &texts {
        w.insert_json("parts", &object(&format!(r#"{{"n":{text}}}"#))).unwrap();
    }
    w.commit().unwrap();
    for (i, text) in texts.iter().enumerate() {
        let found = ids(&test, &format!("parts | where n = {text} | select id"), Params::default());
        assert_eq!(found, [Value::Int(i as i64 + 1)], "{text}");
    }
}
