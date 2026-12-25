//! Fields that a query computes from the other fields of the record.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Check, Computed, Date, Field, Type};
use serde_json::{Value as Json, json};

fn computed(fields: &[(&str, &str)]) -> Vec<Computed> {
    let one = |(name, expression): &(&str, &str)| Computed {
        name: (*name).to_owned(),
        expression: (*expression).to_owned(),
    };
    fields.iter().map(one).collect()
}

fn set(test: &TestDb, fields: &[(&str, &str)]) -> Result<(), String> {
    let fields = computed(fields);
    let result = test.db.change(move |w| w.set_computed("bills", fields.clone()));
    result.map_err(|error| error.to_string())
}

fn add(test: &TestDb, collection: &'static str, record: Json) -> Result<u64, String> {
    let result = test.db.change(move |w| w.insert_json(collection, record.as_object().unwrap()));
    result.map_err(|error| error.to_string())
}

fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let field = |name: &str, ty: &str| Field::new(name, ty.parse::<Type>().unwrap());
    let fields = vec![
        field("net", "decimal"),
        field("status", "choice [draft, sent, paid]").indexed(),
        field("due", "date"),
        field("count", "int"),
        field("parent", "link bills"),
    ];
    let lines = vec![field("bill", "link bills")];
    test.db
        .change(move |w| {
            w.create_collection("bills", fields.clone())?;
            w.create_collection("lines", lines.clone())
        })
        .unwrap();
    for (net, status, due) in [
        (10, "sent", "2020-01-01"),
        (20, "paid", "2020-01-01"),
        (30, "sent", "9000-01-01"),
        (40, "sent", "2021-01-01"),
    ] {
        add(&test, "bills", json!({ "net": net, "status": status, "due": due })).unwrap();
    }
    add(&test, "lines", json!({ "bill": 1 })).unwrap();
    test
}

const FIELDS: [(&str, &str); 2] =
    [("overdue", "status = \"sent\" and due < today()"), ("gross", "net * 1.2")];

#[test]
fn a_query_uses_a_computed_field_like_another_one() {
    let test = bills("computed");
    set(&test, &FIELDS).unwrap();
    assert_eq!(test.rows("bills | where overdue | select id, gross"), "[[1,12],[4,48]]");
    assert_eq!(test.rows("bills | sort -gross | take 1 | select id, big = gross"), "[[4,48]]");
    assert_eq!(
        test.rows("bills | group overdue | agg count(), sum(gross) | sort overdue"),
        "[[false,2,60],[true,2,60]]"
    );
    // A complete record has the computed fields at the end.
    let result = test.db.query("bills | where id = 1", &Default::default()).unwrap();
    let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "net", "status", "due", "count", "parent", "overdue", "gross"]);
    assert_eq!(result.columns[6].ty, Type::Bool);
    assert_eq!(result.columns[7].ty, Type::Decimal);
    let json = result.into_json();
    assert!(json.contains(r#"[[1,10,"sent","2020-01-01",null,null,true,12]]"#), "{json}");
    // The name stands for its expression, so the planner finds the index in it.
    let paid = json!({ "status": "paid" });
    test.db
        .change(move |w| {
            (0..100).try_for_each(|_| w.insert_json("bills", paid.as_object().unwrap()).map(drop))
        })
        .unwrap();
    let result = test.db.query("bills | where overdue", &Default::default()).unwrap();
    assert_eq!(result.stats.plan, "index bills.status, then filter");

    let snapshot = test.db.read().unwrap();
    let values = snapshot.computed_values("bills", 4).unwrap();
    assert_eq!(values.iter().map(ToString::to_string).collect::<Vec<_>>(), ["true", "48"]);
    assert!(snapshot.computed_values("bills", 999).unwrap().is_empty());
    test.db.check().unwrap();
}

#[test]
fn a_computed_field_has_clear_limits() {
    let test = bills("computed-limits");
    for (name, expression, part) in [
        ("net", "count", "field 'net' is there twice"),
        ("id", "count", "reserved name"),
        ("x", "parent.net", "cannot use another record"),
        ("x", "has(lines)", "cannot use another record"),
        ("x", "parent", "cannot be a link"),
        ("x", "null", "null has no type"),
        ("x", "nett + 1", "did you mean 'net'?"),
        ("x", "net +", "expected"),
        ("x", "net | take 1", "the end of the text"),
        ("x", "x + 1", "is a computed field too"),
    ] {
        let error = set(&test, &[(name, expression)]).unwrap_err();
        assert!(error.contains(part), "{expression}: {error}");
    }
    let error = set(&test, &[("a", "net"), ("b", "a")]).unwrap_err();
    assert!(error.contains("'a' is a computed field too"), "{error}");
    assert!(set(&test, &[("a", "net"), ("a", "net")]).is_err());

    set(&test, &FIELDS).unwrap();
    let error = add(&test, "bills", json!({ "gross": 1 })).unwrap_err();
    assert!(error.contains("'gross' is a computed field of bills"), "{error}");
    let index = test.db.change(|w| w.create_index("bills", "gross"));
    assert!(index.unwrap_err().to_string().contains("is a computed field"));
    assert!(test.error("lines | select bill.gross").contains("is a computed field of bills"));
    assert!(test.error("bills | select id | where overdue").contains("unknown field 'overdue'"));
    assert!(test.error("bills | where gros > 1").contains("did you mean 'gross'?"));
    assert!(test.error("bills | where gross.x > 1").contains("not a link"));
}

#[test]
fn each_record_stays_readable() {
    let test = bills("computed-large");
    set(&test, &[("large", "count * 1000")]).unwrap();
    let error = add(&test, "bills", json!({ "count": i64::MAX })).unwrap_err();
    assert!(error.contains("the computed field 'large'"), "{error}");
    set(&test, &[]).unwrap();
    add(&test, "bills", json!({ "count": i64::MAX })).unwrap();
    // The file keeps the name of the field that is gone, so this one needs another name.
    assert!(set(&test, &[("larger", "count * 1000")]).unwrap_err().contains("bills 5"));
    set(&test, &[("half", "count / 2")]).unwrap();
}

#[test]
fn a_check_can_use_a_computed_field_without_the_clock() {
    let test = bills("computed-check");
    set(&test, &FIELDS).unwrap();
    let checks = |condition: &'static str| {
        let check = Check { condition: condition.to_owned(), message: None };
        test.db.change(move |w| w.set_checks("bills", vec![check.clone()]))
    };
    assert!(checks("not overdue").unwrap_err().to_string().contains("today()"));
    checks("gross < 100").unwrap();
    assert!(add(&test, "bills", json!({ "net": 90 })).is_err());
    // The check needs the field, so the field must stay.
    assert!(set(&test, &[]).is_err());
}

#[test]
fn a_query_cannot_grow_without_a_limit() {
    let test = bills("computed-growth");
    let long = format!("net{}", " + net".repeat(99));
    set(&test, &[("long", &long)]).unwrap();
    let many = vec!["long > 0"; 500].join(" or ");
    let error = test.error(&format!("bills | where {many}"));
    assert!(error.contains("too many times"), "{error}");
    // The deepest expression that a query can have now.
    let deep = format!("{}long{}", "(".repeat(60), " + 1)".repeat(60));
    let deep = format!("bills | where {deep}{} > 0", " + 1".repeat(38));
    assert_eq!(test.rows(&format!("{deep} | agg count()")), "[[4]]");
}

#[test]
fn the_value_changes_with_the_day_and_not_with_the_record() {
    let test = bills("computed-day");
    set(&test, &[("age", "today() - due")]).unwrap();
    let due: Date = "2020-01-01".parse().unwrap();
    let days = Date::today().days() - due.days();
    assert_eq!(test.rows("bills | where id = 1 | select age"), format!("[[{days}]]"));
}
