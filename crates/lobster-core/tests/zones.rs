//! The time zone of a database: days, local times and clock changes.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Check, Database, Field, QueryOptions, Type, Value, Zone};
use serde_json::json;

/// The rows with spaces between the values.
fn rows(db: &Database, query: &str) -> String {
    let result =
        db.query(query, &QueryOptions::default()).unwrap_or_else(|e| panic!("{query}: {e}"));
    let line =
        |row: &Vec<Value<'_>>| row.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
    result.rows.iter().map(line).collect::<Vec<_>>().join("; ")
}

fn payments(test: &TestDb, zone: &str) {
    let zone = Zone::find(zone).unwrap();
    test.db
        .change(move |w| {
            w.set_zone(zone)?;
            w.create_collection(
                "payments",
                vec![Field::new("paid", Type::Timestamp).indexed(), Field::new("due", Type::Date)],
            )?;
            for (paid, due) in [
                // In Berlin, this is the last hour of 2026.
                ("2026-12-31T22:30:00Z", "2026-12-31"),
                // The first hour of 2027.
                ("2026-12-31T23:30:00Z", "2026-12-31"),
                // A local time without an offset.
                ("2027-01-01T09:00", "2027-01-02"),
            ] {
                let record = json!({ "paid": paid, "due": due });
                w.insert_json("payments", record.as_object().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn days_months_and_years_follow_the_zone() {
    let test = TestDb::new("zone-days");
    payments(&test, "Europe/Berlin");
    let db = &test.db;
    assert_eq!(rows(db, "payments | where id = 3 | select paid"), "2027-01-01T08:00:00Z");
    assert_eq!(rows(db, "payments | group y = year(paid) | agg count()"), "2026 1; 2027 2");
    assert_eq!(
        rows(db, "payments | select d = date(paid), m = month(paid), w = weekday(paid)"),
        "2026-12-31 2026-12 4; 2027-01-01 2027-01 5; 2027-01-01 2027-01 5"
    );
    for (condition, ids) in [
        ("paid >= \"2027-01-01\"", "2; 3"),
        ("paid < date(\"2027-01-01\")", "1"),
        ("paid = \"2027-01-01T00:30\"", "2"),
        ("paid = \"2027-01-01T00:30Z\"", ""),
        ("date(paid) = \"2027-01-01\"", "2; 3"),
        // A day compares by its first moment.
        ("paid < due", "3"),
        ("due < paid", "1; 2"),
        ("due in [\"2026-12-30T23:00Z\", \"2027-01-01T12:00Z\"]", "1; 2"),
    ] {
        assert_eq!(
            rows(db, &format!("payments | where {condition} | select id")),
            ids,
            "{condition}"
        );
    }

    // One query can use another zone.
    let ask = |zone: &str, query: &str| {
        let options =
            QueryOptions { zone: Some(Zone::find(zone).unwrap()), ..QueryOptions::default() };
        db.query(query, &options).unwrap().rows
    };
    let years = "payments | group y = year(paid) | agg count()";
    assert_eq!(
        ask("UTC", years),
        [[Value::Int(2026), Value::Int(2)], [Value::Int(2027), Value::Int(1)]]
    );
    assert_eq!(ask("Asia/Tokyo", years), [[Value::Int(2027), Value::Int(3)]]);
}

#[test]
fn local_times_stay_the_same_over_a_clock_change() {
    let test = TestDb::new("zone-moves");
    test.db
        .change(|w| {
            w.set_zone(Zone::find("Europe/Berlin")?)?;
            w.create_collection("visits", vec![Field::new("at", Type::Timestamp)])?;
            for at in ["2026-03-28T09:00", "2026-03-28T02:30", "2026-10-24T09:00"] {
                w.insert_json("visits", json!({ "at": at }).as_object().unwrap())?;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows(
            &test.db,
            "visits | select next = at + 1, back = at + 1 - 1, month = add_months(at, 1)"
        ),
        "2026-03-29T07:00:00Z 2026-03-28T08:00:00Z 2026-04-28T07:00:00Z; \
         2026-03-29T01:30:00Z 2026-03-28T02:30:00Z 2026-04-28T00:30:00Z; \
         2026-10-25T08:00:00Z 2026-10-24T07:00:00Z 2026-11-24T08:00:00Z"
    );
}

#[test]
fn defaults_and_numbers_use_the_day_of_the_zone() {
    let test = TestDb::new("zone-defaults");
    // Between these zones there are 25 hours, so their days are always different.
    let mut days = Vec::new();
    for name in ["Pacific/Kiritimati", "Pacific/Pago_Pago"] {
        let zone = Zone::find(name).unwrap();
        let collection = name.rsplit('/').next().unwrap().to_lowercase();
        let new = collection.clone();
        test.db
            .change(move |w| {
                w.set_zone(zone)?;
                w.create_collection(
                    &new,
                    vec![
                        Field::new("day", Type::Date).default_value("today()"),
                        Field::new("number", Type::String).auto("{year}-{month}-{0}"),
                    ],
                )?;
                w.insert_json(&new, &serde_json::Map::new()).map(drop)
            })
            .unwrap();
        let (year, month, _) = zone.today().parts();
        assert_eq!(
            rows(&test.db, &format!("{collection} | where day = today() | select day, number")),
            format!("{} {year}-{month:02}-1", zone.today())
        );
        days.push(zone.today());
    }
    assert_ne!(days[0], days[1]);
}

#[test]
fn a_new_zone_checks_the_records_again() {
    let test = TestDb::new("zone-checks");
    payments(&test, "UTC");
    assert!(test.db.read().unwrap().catalog().zone.is_none());
    let check = Check { condition: "date(paid) <= due".into(), message: None };
    test.db.change(move |w| w.set_checks("payments", vec![check.clone()])).unwrap();
    let error = test.db.change(|w| w.set_zone(Zone::find("Europe/Berlin")?)).unwrap_err();
    assert!(error.to_string().contains("payments"), "{error}");
    assert_eq!(test.db.read().unwrap().catalog().zone().unwrap(), Zone::UTC);

    test.db.change(|w| w.set_zone(Zone::find("America/New_York")?)).unwrap();
    test.db.check().unwrap();
    let copy = test.path("copy.lobster");
    test.db.backup(&copy).unwrap();
    let setting = Database::open(&copy).unwrap().read().unwrap().catalog().zone.clone().unwrap();
    assert_eq!((&*setting.name, &*setting.rules), ("America/New_York", Zone::rules_version()));
}

#[test]
fn a_query_finds_the_day_in_any_zone() {
    let test = TestDb::new("zone-any");
    payments(&test, "Europe/Berlin");
    let db = &test.db;
    let days = "payments | select a = date(paid), b = date(paid, \"UTC\"), \
                c = date(paid, \"asia/tokyo\")";
    assert_eq!(
        rows(db, days),
        "2026-12-31 2026-12-31 2027-01-01; 2027-01-01 2026-12-31 2027-01-01; \
         2027-01-01 2027-01-01 2027-01-01"
    );
    let group = "payments | group day = date(paid, \"America/New_York\") | agg n = count()";
    assert_eq!(rows(db, group), "2026-12-31 2; 2027-01-01 1");
    let now = "payments | take 1 | select n = date(now(), \"UTC\") = date(now(), \"UTC\")";
    assert_eq!(rows(db, now), "true");
    db.change(|w| w.insert("payments", None, &[Value::Null, Value::Null])).unwrap();
    assert_eq!(rows(db, "payments | where id = 4 | select n = date(paid, \"UTC\")"), "null");
    for (wrong, text) in [
        ("date(paid, \"Berlin\")", "time zone"),
        ("date(due, \"Europe/Berlin\")", "wrong arguments"),
        ("date(paid, 1)", "wrong arguments"),
        ("date(paid, \"UTC\", 1)", "wrong arguments"),
        ("year(paid, \"UTC\")", "wrong arguments"),
    ] {
        let query = format!("payments | select n = {wrong}");
        let error = db.query(&query, &QueryOptions::default()).unwrap_err().to_string();
        assert!(error.contains(text), "{wrong}: {error}");
    }
}
