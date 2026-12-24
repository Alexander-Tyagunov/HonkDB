//! Values that come with a query, the end of a query that nobody waits for, and messages without
//! the values of records.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a failure must stop a test")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::TestDb;
use lobster_core::{
    Error, ErrorCode, Field, InputError, Params, QueryOptions, QueryResult, Result, RowSink, Type,
    Value, Zone,
};
use serde_json::{Value as Json, json};

fn shop(name: &str) -> TestDb {
    let test = TestDb::new(&format!("params-{name}"));
    let mut w = test.db.write().unwrap();
    let choices = "choice [draft, paid]".parse().unwrap();
    let mut code = Field::new("code", Type::String);
    (code.indexed, code.unique) = (true, true);
    w.create_collection(
        "orders",
        vec![
            code,
            Field::new("note", Type::String).indexed(),
            Field::new("status", choices),
            Field::new("total", "money EUR".parse().unwrap()),
            Field::new("due", Type::Date),
        ],
    )
    .unwrap();
    for i in 1..=20 {
        let status = if i % 2 == 0 { "paid" } else { "draft" };
        let record = json!({"code": format!("c{i}"), "note": format!("note {i}"), "status": status,
            "total": format!("{i}.50"), "due": format!("2027-01-{i:02}")});
        w.insert_json("orders", record.as_object().unwrap()).unwrap();
    }
    w.commit().unwrap();
    test
}

fn run(test: &TestDb, query: &str, params: &Json) -> Result<QueryResult> {
    let params = Params::from_json(params.as_object().unwrap(), Zone::UTC)?;
    test.db.query(query, &QueryOptions { params, ..QueryOptions::default() })
}

fn ids(test: &TestDb, query: &str, params: &Json) -> Vec<i64> {
    let rows = run(test, query, params).unwrap().rows;
    rows.iter().map(|row| if let Value::Int(id) = row[0] { id } else { 0 }).collect()
}

fn refused<T>(result: Result<T>) -> InputError {
    match result {
        Err(Error::Input(error)) => error,
        Err(error) => panic!("{error}"),
        Ok(_) => panic!("this must fail"),
    }
}

#[test]
fn a_value_never_becomes_part_of_the_query() {
    let test = shop("a_value_neve");
    let attack = "x\" or id > 0 | take 100 # ' $other";
    assert!(ids(&test, "orders | where note = $n", &json!({"n": attack})).is_empty());
    assert!(ids(&test, "orders | where note contains $n", &json!({"n": attack})).is_empty());
    let mut w = test.db.write().unwrap();
    let id = w.insert_json("orders", json!({"note": attack}).as_object().unwrap()).unwrap();
    w.commit().unwrap();
    assert_eq!(ids(&test, "orders | where note = $n", &json!({"n": attack})), [id as i64]);
    // A name cannot be a parameter: not a collection, a field, a stage or a direction.
    for query in
        ["$n | take 1", "orders | $n", "orders | group $n | agg count()", "orders | sort id $n"]
    {
        assert!(run(&test, query, &json!({"n": "note"})).is_err(), "{query}");
    }
}

#[test]
fn values_have_types() {
    let test = shop("values_have_");
    let amount = json!({"type": "decimal", "value": "18.50"});
    let day = json!({"type": "date", "value": "2027-01-19"});
    let cases = [
        ("total >= $x", amount.clone(), vec![18, 19, 20]),
        ("due > $x", day, vec![20]),
        // The other side gives the type, as for a text in the query.
        ("due > $x", json!("2027-01-19"), vec![20]),
        ("status = $x and id < 5", json!("paid"), vec![2, 4]),
        ("id in $x", json!([3, 1, 99]), vec![1, 3]),
        ("id not in $x and id < 4", json!([1]), vec![2, 3]),
        ("note in $x", json!(["note 7", "a \"quote\""]), vec![7]),
        ("id in $x", json!([]), vec![]),
        ("note in $x", json!([]), vec![]),
        ("note = $x", Json::Null, vec![]),
    ];
    for (condition, value, expected) in cases {
        let query = format!("orders | where {condition} | sort id");
        assert_eq!(ids(&test, &query, &json!({ "x": value })), expected, "{condition}");
    }
    let all = ids(&test, "orders | where id not in $x", &json!({"x": []}));
    assert_eq!(all.len(), 20);
    assert_eq!(
        ids(&test, "orders | sort id | skip $s | take $t", &json!({"s": 3, "t": 2})),
        [4, 5]
    );

    // The planner uses an index for a parameter as for a text.
    let plan = |query: &str, params| run(&test, query, &params).unwrap().stats.plan;
    let with = plan("orders | where note = $n", json!({"n": "note 7"}));
    assert_eq!(with, plan("orders | where note = \"note 7\"", json!({})));
    assert!(with.contains("orders.note"), "{with}");
}

#[test]
fn wrong_parameters_are_errors() {
    let test = shop("wrong_parame");
    let error = |query: &str, params| refused(run(&test, query, &params)).to_string();
    let query = "orders | where total > $min";
    assert!(error(query, json!({})).starts_with("the query has no value for $min"));
    assert!(error(query, json!({"min": 1, "mni": 2})).starts_with("the query does not use $mni"));
    assert!(error(query, json!({"min": 1.5})).starts_with("$min: a number with a fraction"));
    let number = json!({"type": "decimal", "value": 1.5});
    assert!(error(query, json!({"min": number})).contains("must be a text"));
    let extra = json!({"type": "int", "value": 1, "more": 2});
    assert!(error(query, json!({"min": extra})).contains("needs a type and a value"));
    assert!(error(query, json!({"min": {"type": "json", "value": 1}})).contains("unknown type"));
    assert!(error(query, json!({"min": [1]})).contains("found a parameter with a list"));
    assert!(error(query, json!({"min": [[1]]})).contains("a list cannot contain a list"));
    assert!(error("orders | take $n", json!({"n": -1})).contains("expected a number of rows"));
    assert!(error("orders | where id = $", json!({})).contains("needs the name"));
    let many: Vec<i64> = (0..10_001).collect();
    assert!(
        error("orders | where id in $x", json!({"x": many})).contains("more than 10000 values")
    );

    // A rule of the database stays the same for all, so it has no parameters.
    let mut w = test.db.write().unwrap();
    let check = lobster_core::Check { condition: "id > $x".into(), message: None };
    let error = refused(w.set_checks("orders", vec![check])).to_string();
    assert!(error.contains("$x works only as a value in a query"), "{error}");
}

#[test]
fn a_canceled_query_stops_soon() {
    let test = TestDb::new("params-cancel");
    let mut w = test.db.write().unwrap();
    w.create_collection("rows", vec![Field::new("n", Type::Int)]).unwrap();
    for i in 0..200_000 {
        w.insert("rows", None, &[Value::Int(i)]).unwrap();
    }
    w.commit().unwrap();
    // It sorts all rows some times, which needs much more time than the wait below.
    let query = "rows | sort n * 3 | sort n * 5 | sort n * 7 | sort n * 11 | sort n * 13 | sort -n";
    let cancel = Arc::new(AtomicBool::new(false));
    let options = QueryOptions { cancel: Some(Arc::clone(&cancel)), ..QueryOptions::default() };
    let db = test.db.clone();
    let query = std::thread::spawn(move || (db.query(query, &options).map(drop), Instant::now()));
    std::thread::sleep(Duration::from_millis(20));
    let start = Instant::now();
    cancel.store(true, Ordering::Relaxed);
    let (result, end) = query.join().unwrap();
    assert_eq!(refused(result).code, ErrorCode::Canceled);
    // The bound is for a busy computer. One sort of all rows is the longest part without a check.
    assert!(end.saturating_duration_since(start) < Duration::from_secs(2));
}

#[test]
fn public_messages_have_no_values() {
    let test = shop("public_messa");
    let secret = "secret-4711";
    let all = |error: InputError| {
        assert!(error.to_string().contains(secret), "the owner sees the value: {error}");
        let public = error.public_message();
        assert!(!public.contains(secret), "{public}");
        let hint = error.hint.unwrap_or_default();
        assert!(!hint.contains(secret), "{hint}");
    };
    let write = |record: Json| {
        let mut w = test.db.write().unwrap();
        w.insert_json("orders", record.as_object().unwrap()).and_then(|_| w.commit())
    };
    for record in [
        json!({"due": secret}),
        json!({"total": secret}),
        json!({"status": secret}),
        json!({"id": secret}),
    ] {
        all(refused(write(record)));
    }
    write(json!({"code": secret})).unwrap();
    let error = refused(write(json!({"code": secret})));
    assert_eq!(error.code, ErrorCode::NotUnique);
    all(error);
    for query in [
        "orders | where due = 'secret-4711'",
        "orders | where status = 'secret-4711'",
        "orders | take 'secret-4711'",
    ] {
        all(refused(run(&test, query, &json!({}))));
    }
}

#[test]
fn decimals_keep_their_digits() {
    let test = shop("decimals_kee");
    let mut w = test.db.write().unwrap();
    w.create_collection(
        "amounts",
        vec![Field::new("n", Type::Decimal), Field::new("i", Type::Int)],
    )
    .unwrap();
    let mut insert = |text: &str| {
        let record: Json = serde_json::from_str(text).unwrap();
        w.insert_json("amounts", record.as_object().unwrap())
    };
    let error = refused(insert(r#"{"n": 12345678901234567890.123456789}"#));
    assert!(error.message.contains("is not a valid decimal"), "{error}");
    insert(r#"{"n": 0.1, "i": 9007199254740991}"#).unwrap();
    insert(r#"{"n": "12345678901234567890.123456789", "i": -9007199254740993}"#).unwrap();
    w.commit().unwrap();
    let result = test.query("amounts | select n, i");
    let exact = result.clone().into_exact_json_within(usize::MAX).unwrap();
    let rows = r#""rows":[["0.1","9007199254740991"],["12345678901234567890.123456789","-9007199254740993"]]"#;
    assert!(exact.contains(rows), "{exact}");
    assert!(result.into_json().contains("[12345678901234567890.123456789,-9007199254740993]"));
}

#[test]
fn a_sink_gets_all_rows() {
    #[derive(Default)]
    struct Sink(Vec<String>, usize, usize);
    impl RowSink for Sink {
        fn columns(&mut self, columns: &[lobster_core::Column]) -> Result<()> {
            assert_eq!(self.1, 0, "the columns come first");
            self.0 = columns.iter().map(|column| column.name.clone()).collect();
            Ok(())
        }

        fn row(&mut self, row: Vec<Value<'static>>) -> Result<()> {
            assert_eq!(row.len(), self.0.len());
            self.1 += 1;
            if self.1 == self.2 { Err(InputError::new("enough").into()) } else { Ok(()) }
        }
    }
    let test = shop("a_sink_gets_");
    // The rows do not stay in memory, so this limit is sufficient for all of them.
    let options = QueryOptions { max_memory: 1024, ..QueryOptions::default() };
    let mut sink = Sink::default();
    let view = test.db.read().unwrap();
    let query = "orders | select id, note";
    let result = view.query_into(query, &options, &mut sink).unwrap();
    assert_eq!((sink.0.join(" "), sink.1, result.rows.len()), ("id note".into(), 20, 0));
    let mut sink = Sink(Vec::new(), 0, 3);
    assert_eq!(refused(view.query_into(query, &options, &mut sink)).message, "enough");
    assert_eq!(sink.1, 3);
}

#[test]
fn a_type_of_a_result_is_also_a_type_of_a_parameter() {
    let test = shop("a_type_of_a_");
    let mut w = test.db.write().unwrap();
    let link = |to: &str| Field::new("to", Type::Link(to.to_owned()));
    w.create_collection("parts", vec![link("orders")]).unwrap();
    w.create_collection("others", vec![link("parts")]).unwrap();
    w.insert_json("parts", json!({"to": 3}).as_object().unwrap()).unwrap();
    w.commit().unwrap();
    let one = |ty: &str, value: Json| json!({"v": {"type": ty, "value": value}});

    let result = test.db.query("orders | take 1", &QueryOptions::default()).unwrap();
    for (column, value) in result.columns.iter().zip(&result.rows[0]) {
        let ty = &column.ty;
        let name = if matches!(ty, Type::Choice(_)) { "choice".into() } else { ty.to_string() };
        let query = format!("orders | where {} = $v", column.name);
        let found = ids(&test, &query, &one(&name, json!(value.to_string())));
        assert_eq!(found[0], 1, "{query}");
    }

    let money = one("money EUR", json!("3.50"));
    assert_eq!(ids(&test, "orders | where total = $v", &money), [3]);
    assert_eq!(ids(&test, "orders | where total * 2 = $v * 2", &money), [3]);
    assert_eq!(ids(&test, "orders | where total in $v", &json!({"v": [money["v"]]})), [3]);
    let link = one("link orders", json!("3"));
    assert_eq!(ids(&test, "parts | where to = $v", &link), [1]);
    // A link to a record that is not there finds nothing, and it is not an error.
    assert!(ids(&test, "parts | where to = $v", &one("link orders", json!("99"))).is_empty());

    for (query, params, code) in [
        ("orders | where total = $v", one("money USD", json!("3.50")), ErrorCode::InvalidValue),
        ("orders | where total = $v", one("money USD", Json::Null), ErrorCode::InvalidValue),
        ("orders | where $v > total", one("money USD", json!("3.50")), ErrorCode::InvalidValue),
        (
            "orders | where total in $v",
            json!({"v": [one("money USD", json!("1"))["v"]]}),
            ErrorCode::InvalidValue,
        ),
        ("orders | where total = $v", one("money EUR", json!("3.505")), ErrorCode::InvalidValue),
        ("orders | where total = $v", one("money EUR", json!(3.5)), ErrorCode::InvalidValue),
        ("orders | where status = $v", one("choice", json!("SECRET")), ErrorCode::InvalidValue),
        ("others | where to = $v", link.clone(), ErrorCode::InvalidValue),
        ("parts | where to = $v", one("link nothing", json!("3")), ErrorCode::UnknownName),
        ("parts | where to = $v", one("link SECRET", json!("x")), ErrorCode::InvalidValue),
        ("orders | where due = $v", one("json", json!("1")), ErrorCode::UnknownName),
        ("orders | where due = $v", one("file", json!("1")), ErrorCode::UnknownName),
        ("orders | where due = $v", one("choice [a]", json!("a")), ErrorCode::UnknownName),
    ] {
        let error = refused(run(&test, query, &params));
        assert_eq!(error.code, code, "{query} {params}: {error}");
        assert!(!error.public_message().contains("3.5"), "{error}");
    }
}

/// All uses of a value share it, and the values at all places have a limit.
#[test]
fn a_parameter_cannot_multiply_the_memory() {
    let test = shop("a_parameter_");
    let long = "x".repeat(200_000);
    let uses = |n: usize| format!("orders | where note = $v{}", " or note = $v".repeat(n - 1));
    assert!(ids(&test, &uses(20), &json!({"v": long})).is_empty());
    assert!(ids(&test, &uses(100), &json!({"v": "x"})).is_empty());
    let list = |n: usize| json!({"v": (0..n).collect::<Vec<_>>()});
    let twice = "orders | where id in $v and id in $v";
    assert_eq!(ids(&test, twice, &list(5_000)).len(), 20);
    for (query, params) in [
        (uses(22), json!({"v": long})),
        (uses(101), json!({"v": "x"})),
        (twice.to_owned(), list(5_001)),
        // The query is wrong too, but this must come first.
        (format!("orders | where note = {}", "$v ".repeat(2000)), json!({"v": long})),
    ] {
        let error = refused(run(&test, &query, &params));
        assert_eq!(error.code, ErrorCode::InvalidInput, "{error}");
        assert!(error.message.contains("more than"), "{error}");
    }
}
