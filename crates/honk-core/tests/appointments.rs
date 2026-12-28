//! Local times with a time zone of their own.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use honk_core::{Database, Field, QueryOptions, Type, Value};
use serde_json::json;

fn rows(db: &Database, query: &str) -> String {
    let result =
        db.query(query, &QueryOptions::default()).unwrap_or_else(|e| panic!("{query}: {e}"));
    let line =
        |row: &Vec<Value<'_>>| row.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
    result.rows.iter().map(line).collect::<Vec<_>>().join("; ")
}

/// The words at the start of the file.
fn first_pages(test: &TestDb) -> String {
    let bytes = std::fs::read(test.path("test.honk")).unwrap();
    String::from_utf8_lossy(&bytes[..8192]).into_owned()
}

fn visits(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let fields = vec![
                Field::new("start", Type::Appointment),
                Field::new("seen", Type::Timestamp).indexed(),
            ];
            w.create_collection("visits", fields)?;
            for (start, seen) in [
                (Some("2027-05-03T09:00[Europe/Paris]"), "2027-05-03T07:00:00Z"),
                (Some("2027-05-03T08:00[America/New_York]"), "2027-05-03T07:00:00Z"),
                (Some("2027-05-03T08:00[Europe/London]"), "2027-05-04T00:00:00Z"),
                (None, "2027-05-04T00:00:00Z"),
            ] {
                let record = json!({ "start": start, "seen": seen });
                w.insert_json("visits", record.as_object().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
    test
}

#[test]
fn an_appointment_keeps_its_place_and_compares_by_its_moment() {
    let test = visits("appointment-compare");
    let db = &test.db;
    assert_eq!(
        rows(db, "visits | where id = 1 | select start"),
        "2027-05-03T09:00:00[Europe/Paris]"
    );
    // Paris and London are the same moment, and New York is five hours later.
    assert_eq!(rows(db, "visits | where start != null | sort -start | take 1 | select id"), "2");
    for (condition, ids) in [
        ("start = \"2027-05-03T09:00[Europe/Paris]\"", "1; 3"),
        ("start = \"2027-05-03T07:00:00Z\"", "1; 3"),
        ("start > \"2027-05-03T07:00\"", "2"),
        ("start < \"2027-05-04\"", "1; 2; 3"),
        ("start < now()", ""),
        ("start = seen", "1"),
        ("seen < start", "2"),
        ("start in [\"2027-05-03T08:00[America/New_York]\", null]", "2; 4"),
        ("start = null", "4"),
        ("date(start) = \"2027-05-03\"", "1; 2; 3"),
        ("date(start, \"Asia/Tokyo\") = \"2027-05-03\"", "1; 2; 3"),
        ("date(start, \"Pacific/Kiritimati\") = \"2027-05-04\"", "2"),
    ] {
        assert_eq!(
            rows(db, &format!("visits | where {condition} | select id")),
            ids,
            "{condition}"
        );
    }
}

#[test]
fn a_move_keeps_the_time_on_the_wall() {
    let test = visits("appointment-move");
    let db = &test.db;
    // The clocks in Paris change on 31 October 2027.
    for (value, shown) in [
        ("start + 200", "2027-11-19T09:00:00[Europe/Paris]"),
        ("add_months(start, -1)", "2027-04-03T09:00:00[Europe/Paris]"),
        ("workdays(start, 5)", "2027-05-10T09:00:00[Europe/Paris]"),
        ("month(start)", "2027-05"),
        ("date(start + 200, \"UTC\")", "2027-11-19"),
    ] {
        let query = format!("visits | where id = 1 | select n = {value}");
        assert_eq!(rows(db, &query), shown, "{value}");
    }
    // The same moment in two places is two groups.
    let groups = "visits | group start | agg n = count() | agg n = count()";
    assert_eq!(rows(db, groups), "4");
}

#[test]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
fn the_file_names_the_feature_and_a_copy_keeps_the_values() {
    let test = visits("appointment-feature");
    let text = first_pages(&test);
    assert!(text.contains("appointments"), "{text}");
    let json = test.db.query("visits | take 1", &QueryOptions::default()).unwrap().into_json();
    assert!(json.contains("[1,\"2027-05-03T09:00:00[Europe/Paris]\","), "{json}");
    assert_eq!(test.db.check().unwrap().records, 4);
}

#[test]
fn an_index_and_a_wrong_value_are_refused() {
    let test = visits("appointment-wrong");
    let error = |field: Field| {
        test.db
            .change(move |w| w.create_collection("t", vec![field.clone()]))
            .unwrap_err()
            .to_string()
    };
    assert!(error(Field::new("a", Type::Appointment).indexed()).contains("cannot have an index"));
    for wrong in ["2027-05-03", "2027-05-03T09:00[Mars/Base]", "soon"] {
        let error = test
            .db
            .change(move |w| {
                let record = json!({ "start": wrong });
                w.insert_json("visits", record.as_object().unwrap()).map(drop)
            })
            .unwrap_err();
        assert!(matches!(error, honk_core::Error::Input(_)), "{error}");
    }
}
