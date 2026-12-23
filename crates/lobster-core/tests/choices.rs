//! Fields with a fixed list of choices.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, QueryOptions, Replace, Result, Rules, Type, Writer};
use serde_json::{Value as Json, json};

const LIST: &str = "choice [draft, sent, paid, void]";

fn insert(writer: &mut Writer<'_>, record: &Json) -> Result<u64> {
    writer.insert_json("bills", record.as_object().unwrap())
}

/// Bills with the status `paid`, `draft`, null, `sent`, and again. `plain` has no index.
fn bills(name: &str, ty: &str) -> TestDb {
    let test = TestDb::new(name);
    let ty: Type = ty.parse().unwrap();
    test.db
        .change(move |w| {
            let fields = vec![
                Field::new("status", ty.clone()).indexed(),
                Field::new("plain", ty.clone()),
                Field::new("total", Type::Int),
            ];
            w.create_collection("bills", fields)?;
            w.create_collection("lines", vec![Field::new("bill", Type::Link("bills".into()))])?;
            for n in 0..40 {
                let status =
                    [json!("paid"), json!("draft"), Json::Null, json!("sent")][n % 4].clone();
                let id = insert(w, &json!({ "status": status, "plain": status, "total": n }))?;
                w.insert_json("lines", json!({ "bill": id }).as_object().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
    test
}

fn error(test: &TestDb, query: &str) -> String {
    test.db.query(query, &QueryOptions::default()).unwrap_err().to_string()
}

fn set(test: &TestDb, field: &'static str, names: &[&str], replace: Json) -> Result<()> {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    let replace: Replace = serde_json::from_value(replace).unwrap();
    let result = test.db.change(move |w| w.set_choices("bills", field, &names, &replace));
    test.db.check().unwrap();
    result
}

/// The index and a scan must give the same rows for each question.
fn same_with_and_without_the_index(test: &TestDb, names: &[&str]) {
    let mut filters = vec!["X = null".to_owned(), "X != null".to_owned()];
    for name in names {
        for op in ["=", "!=", "<", "<=", ">", ">="] {
            filters.push(format!("X {op} \"{name}\""));
        }
        filters.push(format!("X in [\"{name}\", \"{}\"]", names[0]));
        filters.push(format!("X starts_with \"{}\"", &name[..1]));
    }
    for filter in filters {
        let rows = |field: &str| {
            let filter = filter.replace('X', field);
            test.rows(&format!("bills | where {filter} | sort id | select id, {field}"))
        };
        assert_eq!(rows("status"), rows("plain"), "{filter}");
    }
    for query in
        ["group X | agg n = count(), sum(total)", "group X | agg count()", "sort -X, id | select X"]
    {
        let rows = |field: &str| test.rows(&format!("bills | {}", query.replace('X', field)));
        assert_eq!(rows("status"), rows("plain"), "{query}");
    }
}

#[test]
fn a_query_uses_the_names_and_the_order_of_the_list() {
    let test = bills("choices", LIST);
    same_with_and_without_the_index(&test, &["draft", "sent", "paid", "void"]);
    let groups = r#"[[null,10],["draft",10],["sent",10],["paid",10]]"#;
    assert_eq!(test.rows("bills | group status | agg count()"), groups);
    assert_eq!(test.rows("bills | where status >= \"sent\" | agg count()"), "[[20]]");
    assert_eq!(test.rows("bills | agg min(status), max(status)"), r#"[["draft","paid"]]"#);
    assert_eq!(test.rows("lines | where bill.status = \"sent\" | agg count()"), "[[10]]");
    assert_eq!(test.rows("lines | take 1 | select bill.status"), r#"[["paid"]]"#);
    assert_eq!(test.rows("bills | take 1 | select x = upper(status)"), r#"[["PAID"]]"#);
    let result = test.query("bills | take 1 | select status").into_json();
    assert!(result.contains(r#""types":["choice"]"#), "{result}");
}

#[test]
fn an_unknown_name_is_an_error_with_the_nearest_one() {
    let test = bills("unknown", LIST);
    let near = "did you mean 'paid'?";
    assert!(error(&test, "bills | where status = \"payed\"").contains(near));
    assert!(error(&test, "bills | where status in [\"payed\"]").contains(near));
    assert!(error(&test, "bills | where status = 3").contains("cannot compare"));
    let result = test.db.change(|w| insert(w, &json!({ "status": "payed" })));
    assert!(result.unwrap_err().to_string().contains(near));
}

#[test]
fn a_list_can_change_and_the_records_keep_their_values() {
    let test = bills("change", LIST);
    // A new order, a new choice and a new name.
    let names = ["paid", "open", "sent", "draft"];
    for field in ["status", "plain"] {
        set(&test, field, &names, json!({ "void": "open" })).unwrap();
    }
    same_with_and_without_the_index(&test, &names);
    let groups = r#"[[null,10],["paid",10],["sent",10],["draft",10]]"#;
    assert_eq!(test.rows("bills | group status | agg count()"), groups);

    // Records have the choice, so it needs a replacement.
    let before = test.rows("bills");
    let text = set(&test, "status", &["paid", "sent"], json!({})).unwrap_err().to_string();
    assert!(
        text.contains("10 records of bills have a 'status' that is not in the list: \"draft\""),
        "{text}"
    );
    assert_eq!(test.rows("bills"), before);
    let wrong = set(&test, "status", &["paid"], json!({ "draft": "payed" })).unwrap_err();
    assert!(wrong.to_string().contains("did you mean 'paid'?"));
    assert!(set(&test, "status", &["paid"], json!({ "paid": null })).is_err());

    for field in ["status", "plain"] {
        set(&test, field, &["sent", "paid"], json!({ "draft": "sent", "open": null })).unwrap();
    }
    same_with_and_without_the_index(&test, &["sent", "paid"]);
    let groups = r#"[[null,10],["sent",20],["paid",10]]"#;
    assert_eq!(test.rows("bills | group status | agg count()"), groups);
}

#[test]
fn a_text_field_can_become_a_choice() {
    let test = bills("text", "string");
    let text = set(&test, "status", &["draft", "paid"], json!({})).unwrap_err().to_string();
    assert!(
        text.contains("10 records of bills have a 'status' that is not in the list: \"sent\""),
        "{text}"
    );
    for field in ["status", "plain"] {
        set(&test, field, &["paid", "sent", "new"], json!({ "draft": "new" })).unwrap();
    }
    same_with_and_without_the_index(&test, &["paid", "sent", "new"]);
    let groups = r#"[[null,10],["paid",10],["sent",10],["new",10]]"#;
    assert_eq!(test.rows("bills | group status | agg count()"), groups);
    assert!(
        set(&test, "total", &["a"], json!({}))
            .unwrap_err()
            .to_string()
            .contains("'total' is a int")
    );
}

#[test]
fn the_rules_also_work_for_a_choice() {
    let test = bills("rules", LIST);
    test.db
        .change(|w| {
            w.set_rules(
                "bills",
                "plain",
                Rules {
                    required: false,
                    unique: false,
                    default: Some(json!("draft")),
                    ..Rules::default()
                },
            )
        })
        .unwrap();
    test.db.change(|w| insert(w, &json!({ "status": "void" }))).unwrap();
    assert_eq!(test.rows("bills | where id = 41 | select plain"), r#"[["draft"]]"#);
    // The default gets the new name too.
    set(&test, "plain", &["open", "sent", "paid"], json!({ "draft": "open" })).unwrap();
    let text = {
        let snapshot = test.db.read().unwrap();
        snapshot.catalog().collection("bills").unwrap().fields[1].to_string()
    };
    assert_eq!(text, "plain: choice [open, sent, paid] = open");
    let wrong = test.db.change(|w| {
        w.set_rules(
            "bills",
            "status",
            Rules { required: false, unique: false, default: Some(json!("x")), ..Rules::default() },
        )
    });
    assert!(wrong.unwrap_err().to_string().contains("the default of 'status'"));
}
