//! The language, the error hints, and the link rules on a small shop.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Error, Field, QueryOptions, Result, Type, Writer};
use serde_json::json;

fn insert(writer: &mut Writer<'_>, collection: &str, record: &serde_json::Value) -> Result<u64> {
    writer.insert_json(collection, record.as_object().unwrap())
}

fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut w = test.db.write().unwrap();
    let customer = || Type::Link("customers".into());
    w.create_collection(
        "customers",
        vec![
            Field::new("name", Type::String),
            Field::new("country", Type::String),
            Field::new("referrer", Type::String),
            Field::new("extra", Type::Json),
        ],
    )
    .unwrap();
    w.create_collection(
        "orders",
        vec![
            Field::new("customer", customer()),
            Field::new("status", Type::String).indexed(),
            Field::new("total", Type::Decimal),
            Field::new("items", Type::Int),
            Field::new("placed", Type::Date),
        ],
    )
    .unwrap();
    insert(&mut w, "customers", &json!({"name": "Ada", "country": "UK", "extra": {"vip": true}}))
        .unwrap();
    insert(&mut w, "customers", &json!({"name": "Bo", "country": "SE"})).unwrap();
    for (customer, status, total, items, placed) in [
        (json!(1), "paid", "120.10", 3, "2025-01-10"),
        (json!(1), "open", "0.20", 1, "2025-01-20"),
        (json!(2), "paid", "35.50", 2, "2025-02-01"),
        (json!(null), "paid", "9.99", 4, "2025-02-03"),
    ] {
        let order = json!({
            "customer": customer, "status": status, "total": total, "items": items, "placed": placed
        });
        insert(&mut w, "orders", &order).unwrap();
    }
    w.commit().unwrap();
    test
}

#[test]
fn queries_give_the_documented_results() {
    let shop = shop("language");
    for (query, rows) in [
        ("orders | where total > 100", r#"[[1,1,"paid",120.1,3,"2025-01-10"]]"#),
        ("orders | sort -total | take 2 | select id, total", "[[1,120.1],[3,35.5]]"),
        ("orders | sort total desc | skip 1 | take 1 | select id", "[[3]]"),
        (
            "orders | where customer.country = 'UK' | select id, customer.name",
            r#"[[1,"Ada"],[2,"Ada"]]"#,
        ),
        ("orders | select id, customer | where customer.name = 'Bo'", "[[3,2]]"),
        ("orders | where customer.id = 2 | select id", "[[3]]"),
        ("orders | where customer = null | select id", "[[4]]"),
        ("orders | where status == \"paid\" && items in (2, 4) | select id", "[[3],[4]]"),
        ("orders | where not status = 'paid' or total < 10 | select id", "[[2],[4]]"),
        (
            "orders | where placed >= '2025-01-15' AND placed < '2025-02-02' | select id",
            "[[2],[3]]",
        ),
        ("orders | select id, each = total / items | take 2", "[[1,40.033333333],[2,0.2]]"),
        ("orders | select id, r = round(total / items, 1) | take 1", "[[1,40]]"),
        ("orders | where (2 + 3) * 2 = 8 or 2 + 3 * 2 = id + 7 | select id", "[[1]]"),
        ("orders | where placed - 5 > '2025-01-26' | select id", "[[3],[4]]"),
        (
            "orders | group status | agg count(), sum(total)",
            r#"[["open",1,0.2],["paid",3,165.59]]"#,
        ),
        (
            "orders | group customer.country | agg n = count(), avg(total) | sort -n",
            r#"[["UK",2,60.15],[null,1,9.99],["SE",1,35.5]]"#,
        ),
        (
            "orders | group month = month(placed) | agg revenue = sum(total * items) | where revenue > 100",
            r#"[["2025-01",360.5],["2025-02",110.96]]"#,
        ),
        ("orders | where id > 99 | agg count(), sum(items), max(total)", "[[0,0,null]]"),
        ("customers | where name contains 'd' | select extra", r#"[[{"vip":true}]]"#),
        ("customers | where upper(name) starts_with 'B' | select id", "[[2]]"),
        ("orders | take 0", "[]"),
        ("orders # a comment\n | take 1 | select items;", "[[3]]"),
    ] {
        assert_eq!(shop.rows(query), rows, "{query}");
    }
}

#[test]
fn errors_tell_how_to_correct_the_query() {
    let shop = shop("errors");
    for (query, message) in [
        ("order | take 1", "unknown collection 'order' (did you mean 'orders'?)"),
        ("orders | where totl > 5", "unknown field 'totl' (did you mean 'total'?)"),
        ("orders | limit 5", "unknown stage 'limit' (use 'take')"),
        ("orders | wher total > 5", "unknown stage 'wher' (did you mean 'where'?)"),
        (
            "select * from orders",
            "this is SQL, not LobsterQuery (start with a collection: orders | where total > 100 | take 10)",
        ),
        ("orders | where status = paid", "unknown field 'paid' (put text in quotes: \"paid\")"),
        (
            "orders | where total > '5'",
            "cannot compare decimal with string (use quotes for text, and no quotes for numbers, true and false; in params, give the type: {\"type\": \"int\", \"value\": \"7\"})",
        ),
        (
            "orders | where customer = 'Ada'",
            "cannot compare link customers with string (a link is an id; compare a field of it: customer.name = \"Ada\")",
        ),
        (
            "orders | select status.name",
            "'status' is a string, not a link (only a link can have a dot after it)",
        ),
        (
            "orders | where placed > 'soon'",
            "'soon' is not a valid date (write a date as 2025-01-31)",
        ),
        (
            "orders | select total * 2",
            "this column needs a name (write name = expression, for example: cost = price * quantity)",
        ),
        (
            "orders | group status",
            "expected '| agg' after group, found the end of the query (for example: group status | agg count(), sum(total))",
        ),
        ("orders | where total", "this is not a condition (compare it with a value: total > 100)"),
        ("orders | where total > ", "expected a field or a value, found the end of the query"),
        (
            "orders | where 1 < items < 5",
            "expected 'and' or 'or' between two comparisons, found '<'",
        ),
        ("orders | where status = 'paid", "the text has no closing quote"),
    ] {
        assert_eq!(shop.error(query), message, "{query}");
    }
    let nested = format!("orders | where {}true", "(".repeat(10_000));
    assert_eq!(shop.error(&nested), "the expression is too deep");
}

#[test]
fn the_row_limit_reports_that_rows_are_missing() {
    let shop = shop("limit");
    let run = |max_rows| {
        shop.db.query("orders", &QueryOptions { max_rows, ..QueryOptions::default() }).unwrap()
    };
    assert_eq!((run(3).rows.len(), run(3).stats.truncated), (3, true));
    assert_eq!((run(4).rows.len(), run(4).stats.truncated), (4, false));
}

fn commit_error(writer: Writer<'_>) -> String {
    match writer.commit() {
        Err(Error::Input(error)) => error.message,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_commit_never_leaves_a_broken_link() {
    let shop = shop("links");
    let mut w = shop.db.write().unwrap();
    insert(&mut w, "orders", &json!({"customer": 77})).unwrap();
    assert_eq!(commit_error(w), "orders 5 links to customers 77, which does not exist");

    let mut w = shop.db.write().unwrap();
    w.delete("customers", 2).unwrap();
    assert_eq!(commit_error(w), "orders 3 links to customers 2, which does not exist");

    // The order of changes in one transaction does not matter.
    let mut w = shop.db.write().unwrap();
    insert(&mut w, "orders", &json!({"customer": 3})).unwrap();
    insert(&mut w, "customers", &json!({"name": "Cy"})).unwrap();
    w.update_json("orders", 3, json!({"customer": 1}).as_object().unwrap()).unwrap();
    w.delete("customers", 2).unwrap();
    w.commit().unwrap();
    assert_eq!(shop.rows("orders | where customer = 1 | select id"), "[[1],[2],[3]]");
    assert_eq!(shop.rows("orders | where customer = 2 | select id"), "[]");
    assert_eq!(shop.rows("orders | where id = 5 | select customer.name"), r#"[["Cy"]]"#);
}

#[test]
fn a_snapshot_keeps_its_schema_and_records() {
    let shop = shop("snapshot");
    let before = shop.db.read().unwrap();
    let mut w = shop.db.write().unwrap();
    w.create_collection("notes", vec![Field::new("text", Type::String)]).unwrap();
    w.create_index("orders", "total").unwrap();
    w.delete("orders", 1).unwrap();
    w.commit().unwrap();

    let count = "orders | where total > 100 | agg count()";
    let old = before.query(count, &QueryOptions::default()).unwrap();
    assert_eq!(old.rows, [[lobster_core::Value::Int(1)]]);
    assert!(before.catalog().collection("notes").is_err());
    let new = shop.query(count);
    assert_eq!(new.rows, [[lobster_core::Value::Int(0)]]);
    assert!(new.stats.plan.starts_with("count index orders.total"), "{}", new.stats.plan);
}
