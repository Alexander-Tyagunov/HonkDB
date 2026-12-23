//! Writes at planned times.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Database, Field, Schedule, ScheduleRun, Timestamp, Type, Value, Zone};
use serde_json::json;

fn at(text: &str) -> Timestamp {
    match Value::from_text(text, &Type::Timestamp, Zone::UTC).unwrap() {
        Value::Timestamp(at) => at,
        other => panic!("{other:?}"),
    }
}

fn notes(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let fields = vec![Field::new("text", Type::String), Field::new("day", Type::Date)];
            w.create_collection("notes", fields)
        })
        .unwrap();
    test
}

fn set(db: &Database, rules: &[(&str, &str)]) -> String {
    let one = |(name, rule): &(&str, &str)| Schedule { name: (*name).into(), rule: (*rule).into() };
    let all: Vec<Schedule> = rules.iter().map(one).collect();
    let result = db.change(move |w| w.set_schedules(all.clone()));
    result.map_or_else(|error| error.to_string(), |()| String::new())
}

fn run(db: &Database, now: Timestamp) -> lobster_core::Result<Option<ScheduleRun>> {
    db.change(move |w| w.run_schedule("s", now))
}

/// The planned times after `from`, one after the other.
fn times(rule: &str, from: &str, count: usize) -> Vec<String> {
    let test = notes(&format!("schedule-times-{}", rule.len() * 1000 + from.len() + count));
    let rule = format!("{rule} do delete notes where false");
    assert_eq!(set(&test.db, &[("s", &rule)]), "");
    let snapshot = test.db.read().unwrap();
    let mut now = at(from);
    let mut next = || {
        now = snapshot.schedules(now).unwrap()[0].next.unwrap();
        now.to_string()
    };
    (0..count).map(|_| next()).collect()
}

#[test]
fn the_planned_times_follow_the_clock_of_the_zone() {
    // The clock in Berlin goes from 02:00 to 03:00 on 2027-03-28.
    assert_eq!(
        times("every day at 02:30 \"Europe/Berlin\"", "2027-03-27T00:00:00Z", 3),
        ["2027-03-27T01:30:00Z", "2027-03-28T01:30:00Z", "2027-03-29T00:30:00Z"]
    );
    // It goes from 03:00 to 02:00 on 2027-10-31, so 02:30 is there two times.
    assert_eq!(
        times("every day at 02:30 \"Europe/Berlin\"", "2027-10-30T00:00:00Z", 4)[1..],
        ["2027-10-31T00:30:00Z", "2027-11-01T01:30:00Z", "2027-11-02T01:30:00Z"]
    );
    assert_eq!(
        times("every month on 31 at 09:00", "2027-01-01T00:00:00Z", 3),
        ["2027-01-31T09:00:00Z", "2027-03-31T09:00:00Z", "2027-05-31T09:00:00Z"]
    );
    assert_eq!(
        times("every month on last at 00:00", "2028-01-31T00:00:00Z", 2),
        ["2028-02-29T00:00:00Z", "2028-03-31T00:00:00Z"]
    );
    assert_eq!(
        times("every sunday, Friday at 18:05", "2026-12-23T00:00:00Z", 3),
        ["2026-12-25T18:05:00Z", "2026-12-27T18:05:00Z", "2027-01-01T18:05:00Z"]
    );
    assert_eq!(
        times("every weekday at 08:00", "2026-12-25T08:00:00Z", 1),
        ["2026-12-28T08:00:00Z"]
    );
    assert_eq!(
        times("every 15 minutes", "2026-12-23T10:14:59Z", 2),
        ["2026-12-23T10:15:00Z", "2026-12-23T10:30:00Z"]
    );
    assert_eq!(times("every hour", "2026-12-23T10:00:00Z", 1), ["2026-12-23T11:00:00Z"]);
}

#[test]
fn a_run_happens_one_time_also_after_a_long_stop() {
    let test = notes("schedule-once");
    let db = &test.db;
    let rule = "every day at 09:00 do insert notes { text: \"hello\", day: today() }";
    assert_eq!(set(db, &[("s", rule)]), "");
    // It does not run for a time before its creation.
    assert_eq!(run(db, Timestamp::now()).unwrap(), None);
    let done = run(db, at("2100-01-10T12:00:00Z")).unwrap().unwrap();
    assert_eq!((done.planned, done.writes), (at("2100-01-10T09:00:00Z"), 1));
    assert_eq!(run(db, at("2100-01-10T23:00:00Z")).unwrap(), None);
    // The clock goes back.
    assert_eq!(run(db, at("2100-01-09T23:00:00Z")).unwrap(), None);
    // The same rule again changes nothing.
    assert_eq!(set(db, &[("s", rule)]), "");
    assert_eq!(run(db, at("2100-01-10T23:00:00Z")).unwrap(), None);
    // Five days without a program give one run.
    assert!(run(db, at("2100-01-15T10:00:00Z")).unwrap().is_some());
    assert_eq!(run(db, at("2100-01-15T10:00:00Z")).unwrap(), None);
    assert_eq!(test.rows("notes | agg count()"), "[[2]]");
    db.check().unwrap();
}

#[test]
fn a_missed_run_can_be_skipped() {
    let test = notes("schedule-skip");
    let db = &test.db;
    let rule = "every day at 09:00 skip missed do insert notes { text: \"x\" }";
    assert_eq!(set(db, &[("s", rule)]), "");
    assert!(run(db, at("2100-01-10T12:00:00Z")).unwrap().unwrap().is_skipped);
    assert_eq!(test.rows("notes"), "[]");
    assert!(!run(db, at("2100-01-11T09:00:30Z")).unwrap().unwrap().is_skipped);
    assert_eq!(test.rows("notes | agg count()"), "[[1]]");
}

#[test]
fn a_failed_run_saves_nothing_and_waits_for_the_next_time() {
    let test = notes("schedule-fail");
    let db = &test.db;
    let rule = "every day at 09:00 do insert notes { text: \"x\" }; insert notes { }";
    assert!(set(db, &[("s", rule)]).contains("expected a name"));
    let rule = "every day at 09:00 do insert notes { text: \"x\" }; insert notes { day: today() }";
    db.change(|w| {
        let check = lobster_core::Check { condition: "text != null".into(), message: None };
        w.set_checks("notes", vec![check])
    })
    .unwrap();
    assert_eq!(set(db, &[("s", rule)]), "");
    let now = at("2100-01-10T12:00:00Z");
    let error = run(db, now).unwrap_err().to_string();
    assert!(error.contains("the scheduled action 's': notes: the record breaks"), "{error}");
    let state = || db.read().unwrap().schedules(now).unwrap().remove(0);
    let due = state().due.unwrap();
    db.change(move |w| w.fail_schedule("s", due, &error)).unwrap();
    assert!(state().due.is_none() && state().error.unwrap().contains("breaks"));
    assert_eq!(test.rows("notes"), "[]");
    // An error that the caller does not look at also saves nothing.
    let result = db.change(|w| {
        let _ = w.try_schedule("s");
        Ok(())
    });
    assert!(result.unwrap_err().to_string().contains("cannot be saved"));
    assert_eq!(test.rows("notes"), "[]");
}

#[test]
fn a_run_uses_its_own_zone_and_starts_triggers() {
    let test = notes("schedule-zone");
    let db = &test.db;
    let trigger = lobster_core::Trigger {
        name: "copy".into(),
        rule: "on insert do insert notes { text: \"copy\" }".into(),
    };
    db.change(move |w| w.set_triggers("notes", vec![trigger.clone()])).unwrap();
    // These two zones never have the same date.
    let east = "every hour \"Pacific/Kiritimati\" do insert notes { text: \"east\", day: today() }";
    let west = "every hour \"Etc/GMT+12\" do insert notes { text: \"west\", day: today() }";
    assert_eq!(set(db, &[("east", east), ("west", west)]), "");
    let runs = db
        .change(|w| {
            assert_eq!((w.try_schedule("east")?, w.try_schedule("west")?), (1, 1));
            Ok(w.trigger_runs().to_vec())
        })
        .unwrap();
    assert_eq!((runs.len(), runs[0].collection.as_deref(), runs[1].times), (3, None, 2));
    assert_eq!(test.rows("notes | where text = \"copy\" | agg count()"), "[[2]]");
    let days = "notes | where day != null | sort day | select text";
    assert_eq!(test.rows(days), "[[\"west\"],[\"east\"]]");
}

#[test]
fn a_wrong_rule_is_refused_and_the_schema_stays_correct() {
    let test = notes("schedule-wrong");
    let db = &test.db;
    for (rule, expected) in [
        ("", "expected 'every'"),
        ("every", "expected a number of minutes"),
        ("every day do delete notes where true", "expected 'at'"),
        ("every day at 9:00 do delete notes where true", "write it as 09:00"),
        ("every day at 24:00 do delete notes where true", "the time is not valid"),
        ("every day at 09:60 do delete notes where true", "the time is not valid"),
        ("every 0 minutes do delete notes where true", "from 1 minute"),
        ("every 25 hours do delete notes where true", "to 24 hours"),
        ("every 9999999999999999999 hours do delete notes where true", "expected"),
        ("every month at 09:00 do delete notes where true", "expected 'on'"),
        ("every month on 32 at 09:00 do delete notes where true", "from 1 to 31"),
        ("every hour \"Mars/Base\" do delete notes where true", "unknown time zone"),
        ("every hour skip do delete notes where true", "expected 'missed'"),
        ("every hour do delete notes", "expected 'where'"),
        ("every hour do delete notes where new.text = \"\"", "unknown field"),
        ("every hour do insert notes { text: text }", "unknown field"),
        ("every hour do delete shops where true", "unknown collection"),
    ] {
        let error = set(db, &[("s", rule)]);
        assert!(error.contains(expected), "{rule}: {error}");
    }
    assert!(set(db, &[("s", "every hour do delete notes where true"); 2]).contains("same name"));
    assert_eq!(set(db, &[("s", "every hour do delete notes where text = \"a\"")]), "");
    let error = db
        .change(|w| {
            let choices = ["b".to_owned()];
            w.set_choices("notes", "text", &choices, &lobster_core::Replace::new())
        })
        .unwrap_err();
    assert!(error.to_string().contains("the scheduled action 's'"), "{error}");
    db.change(|w| w.insert_json("notes", json!({ "text": "a" }).as_object().unwrap())).unwrap();
    assert_eq!(db.change(|w| w.try_schedule("s")).unwrap(), 1);
    assert_eq!(set(db, &[]), "");
    assert!(
        run(db, Timestamp::now()).unwrap_err().to_string().contains("unknown scheduled action")
    );
}
