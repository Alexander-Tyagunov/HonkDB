//! `matches` in queries, checks and roles.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::TestDb;
use lobster_core::{
    Access, Check, Column, Computed, Database, Error, ErrorCode, Field, Fit, Params, Pattern,
    QueryOptions, Role, RowFormula, Trigger, Type, Value, Zone,
};
use serde_json::Map;

/// Slow, but legal: less than 1 MiB in a second.
const SLOW: &str = r"(.*[a-m].{12,60}){3}\d";

/// A text that repeats would be fast, because the search keeps what it has seen.
fn slow_text() -> String {
    let mut random = 1_u32;
    let mut letter = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        char::from(b'a' + (random >> 24) as u8 % 26)
    };
    (0..60_000).map(|_| letter()).collect()
}

fn people(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let fields = vec![
        Field::new("name", Type::String),
        Field::new("code", Type::String).indexed(),
        Field::new("size", "choice [small, large]".parse().unwrap()),
        Field::new("boss", Type::Link("people".into())),
    ];
    writer.create_collection("people", fields).unwrap();
    let rows = [
        ("Ada", Some("DE-1"), "small", None),
        ("Bo", Some("FR-22"), "large", Some(1)),
        ("Cy", Some(r"\d"), "large", Some(2)),
        ("Di", None, "small", None),
    ];
    let sizes: Type = "choice [small, large]".parse().unwrap();
    for (name, code, size, boss) in rows {
        let code = code.map_or(Value::Null, |code| Value::Str(code.into()));
        let size = Value::from_text(size, &sizes, Zone::UTC);
        let boss = boss.map_or(Value::Null, Value::Int);
        writer
            .insert("people", None, &[Value::Str(name.into()), code, size.unwrap(), boss])
            .unwrap();
    }
    writer.commit().unwrap();
    test
}

fn names(db: &Database, condition: &str) -> String {
    let query = format!("people | where {condition} | select name");
    let rows = db.query(&query, &QueryOptions::default()).unwrap().rows;
    let name = |row: Vec<Value<'_>>| row[0].to_string();
    rows.into_iter().map(name).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_query_finds_the_values_that_fit() {
    let test = people("patterns");
    let found = |condition: &str| names(&test.db, condition);
    assert_eq!(found(r#"code matches "[A-Z]{2}-\d+""#), "Ada Bo");
    assert_eq!(found(r"code MATCHES '[A-Z]{2}-\d'"), "Ada");
    // The complete value must fit, and null fits nothing.
    assert_eq!(found(r#"code matches "\d""#), "");
    assert_eq!(found(r#"code matches ".*""#), "Ada Bo Cy");
    assert_eq!(found(r#"not code matches "[A-Z]{2}-\d+""#), "Cy Di");
    assert_eq!(found(r#"code != null and not code matches "[A-Z]{2}-\d+""#), "Cy");
    // Choices, linked records and constants.
    assert_eq!(found(r#"size matches "sm.*""#), "Ada Di");
    assert_eq!(found(r#"boss.code matches "[A-Z]+-\d""#), "Bo");
    assert_eq!(found(r#""a1" matches "a\d" and name = "Ada""#), "Ada");
}

#[test]
fn a_pattern_keeps_its_backslashes() {
    let test = people("backslash");
    let found = |condition: &str| names(&test.db, condition);
    // `\.` is a point and not each character, and `\\` is one backslash.
    assert_eq!(found(r#""a.b" matches "a\.b" and name = "Ada""#), "Ada");
    assert_eq!(found(r#""axb" matches "a\.b""#), "");
    assert_eq!(found(r#"code matches "\\d""#), "Cy");
    // Only the quote that would end the text needs a backslash, and its backslash goes away.
    assert_eq!(found(r#""\"" matches "\"" and name = "Ada""#), "Ada");
    assert_eq!(found(r#"'"' matches '\x22' and name = "Ada""#), "Ada");
    // Another text did not change.
    assert_eq!(found(r#"code = "\\d""#), "Cy");
    // A parameter has no quotes, so nothing changes in it.
    let json = serde_json::json!({ "p": r"[A-Z]+-\d+" });
    let params = Params::from_json(json.as_object().unwrap(), Zone::UTC);
    let options = QueryOptions { params: params.unwrap(), ..QueryOptions::default() };
    let rows = test.db.query("people | where code matches $p", &options).unwrap().rows;
    assert_eq!(rows.len(), 2);
}

#[test]
fn only_a_text_or_a_parameter_can_follow_matches() {
    let test = people("pattern-brackets");
    // In brackets, `\d` would become `d` and nobody would see it.
    let conditions = [
        r#"code matches ("\d+")"#,
        r#"code matches (("\d+"))"#,
        r#"code matches name"#,
        r#"code matches lower("\d+")"#,
        r#"code matches -"\d+""#,
    ];
    for condition in conditions {
        let is_right = |error: String| assert!(error.contains("needs a pattern"), "{error}");
        is_right(test.error(&format!("people | where {condition}")));
        is_right(test.error(&format!("people | select x = not {condition}")));
        let mut writer = test.db.write().unwrap();
        let check = Check { condition: condition.into(), message: None };
        is_right(writer.set_checks("people", vec![check]).unwrap_err().to_string());
        let computed = Computed { name: "x".into(), expression: condition.into() };
        is_right(writer.set_computed("people", vec![computed]).unwrap_err().to_string());
        let rule = format!("read people where not {condition}");
        let role = Role { name: "some".into(), rule };
        is_right(writer.set_roles(vec![role]).unwrap_err().to_string());
        let rule =
            format!("on update when {condition} do update people where id = 1 set name = code");
        let trigger = Trigger { name: "x".into(), rule };
        is_right(writer.set_triggers("people", vec![trigger]).unwrap_err().to_string());
    }
    for (wrong, value) in [("($p)", serde_json::json!("a")), ("$p", serde_json::json!(["a"]))] {
        let json = Map::from_iter([("p".to_owned(), value)]);
        let params = Params::from_json(&json, Zone::UTC).unwrap();
        let options = QueryOptions { params, ..QueryOptions::default() };
        let query = format!("people | where code matches {wrong}");
        let error = test.db.query(&query, &options).unwrap_err().to_string();
        assert!(error.contains("needs a pattern"), "{error}");
    }
}

#[test]
fn a_field_can_have_the_name_matches() {
    let test = TestDb::new("matches-field");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("games", vec![Field::new("matches", Type::String)]).unwrap();
    writer.insert("games", None, &[Value::Str("ab".into())]).unwrap();
    writer.commit().unwrap();
    for query in [
        r#"games | where matches = "ab" | sort matches | select matches"#,
        r#"games | where matches matches "a." | group matches | agg count()"#,
    ] {
        assert_eq!(test.query(query).rows.len(), 1, "{query}");
    }
}

#[test]
fn a_wrong_pattern_gives_its_place() {
    let test = people("wrong-pattern");
    let error = |query: &str| match test.db.query(query, &QueryOptions::default()) {
        Err(Error::Input(error)) => error,
        other => panic!("{query}: {other:?}"),
    };
    let query = r#"people | where code matches "a(?=b)""#;
    let place = error(query).span.unwrap();
    assert_eq!(&query[place], "(?=");
    // The brackets move by one byte for each backslash that goes away, so it is the complete text.
    let query = r#"people | where code matches "\"(?=b)""#;
    let place = error(query).span.unwrap();
    assert_eq!(&query[place], r#""\"(?=b)""#);
    for (query, why) in [
        ("people | where id matches \"1\"", "needs text"),
        ("people | where code matches name", "needs a pattern"),
        ("people | where code matches 5", "needs a pattern"),
        ("people | where code matches null", "needs a pattern"),
        (r#"people | where code matches "((a{1000}){1000}){1000}""#, "too large"),
    ] {
        assert!(error(query).to_string().contains(why), "{query}: {}", error(query));
    }
}

#[test]
fn patterns_have_limits() {
    let test = people("pattern-limits");
    let many = |n: usize| {
        let all = vec![r#"code matches "a""#; n].join(" or ");
        test.db.query(&format!("people | where {all}"), &QueryOptions::default())
    };
    assert!(many(20).is_ok());
    assert!(many(21).unwrap_err().to_string().contains("at most 20 patterns"));

    // A computed field counts each time.
    let mut writer = test.db.write().unwrap();
    let expression = r#"code matches "[A-Z]+-\d+""#.to_owned();
    writer.set_computed("people", vec![Computed { name: "ok".into(), expression }]).unwrap();
    writer.commit().unwrap();
    let uses = vec!["ok"; 21].join(" or ");
    assert!(test.error(&format!("people | where {uses}")).contains("at most 20 patterns"));
    assert_eq!(names(&test.db, "ok"), "Ada Bo");
}

#[test]
fn a_slow_pattern_obeys_the_time_of_the_query() {
    let test = TestDb::new("slow-pattern");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("texts", vec![Field::new("text", Type::String)]).unwrap();
    let text = slow_text();
    for _ in 0..100 {
        writer.insert("texts", None, &[Value::Str(text.as_str().into())]).unwrap();
    }
    writer.insert("texts", None, &[Value::Str("a".repeat(70_000).into())]).unwrap();
    writer.commit().unwrap();

    let limit = Duration::from_millis(200);
    // The zone of a role is another path through the same limit.
    for zone in [Zone::UTC, Zone::find("Asia/Tokyo").unwrap()] {
        let options =
            QueryOptions { timeout: Some(limit), zone: Some(zone), ..QueryOptions::default() };
        let start = Instant::now();
        let error = test.db.query(&format!("texts | where text matches '{SLOW}'"), &options);
        let error = error.unwrap_err();
        let is_timeout = matches!(&error, Error::Input(e) if e.code == ErrorCode::QueryTimeout);
        assert!(is_timeout, "{error}");
        // One text can be under way. A debug build is slow.
        let one_text = Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 2 });
        assert!(start.elapsed() < limit + one_text, "{:?}", start.elapsed());
    }
    // `not` must not find a text that nobody tested.
    assert!(test.error(r#"texts | where not text matches "b""#).contains("too long"));
}

/// Twenty different slow patterns, each on `text`.
fn slow_conditions(text: &str) -> String {
    let one = |i: usize| format!(r"not {text} matches '(.*[a-m].{{12,{}}}){{3}}\d'", 40 + i);
    (0..20).map(one).collect::<Vec<_>>().join(" and ")
}

/// Records with 1000 bytes each.
fn short_texts(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    writer.create_collection("texts", vec![Field::new("text", Type::String)]).unwrap();
    let text = slow_text();
    for i in 0..250 {
        let part = &text[i * 200..i * 200 + 1000];
        writer.insert("texts", None, &[Value::Str(part.into())]).unwrap();
    }
    writer.commit().unwrap();
    test
}

#[test]
fn many_short_texts_obey_the_time_too() {
    let test = short_texts("short-texts");
    let limit = Duration::from_millis(200);
    let options = QueryOptions { timeout: Some(limit), ..QueryOptions::default() };
    let within = |start: Instant| {
        // A debug build is slow. Without a look at the clock, it needs much more.
        assert!(start.elapsed() < limit + Duration::from_secs(4), "{:?}", start.elapsed());
    };
    let start = Instant::now();
    let query = format!("texts | where {} | agg count()", slow_conditions("text"));
    assert!(is_timeout(&test.db.query(&query, &options).unwrap_err()));
    within(start);

    // The flag that stops a query works in the same places.
    let start = Instant::now();
    let cancel = Arc::new(AtomicBool::new(true));
    let options = QueryOptions { cancel: Some(cancel), ..QueryOptions::default() };
    let error = test.db.query(&query, &options).unwrap_err();
    assert!(matches!(&error, Error::Input(e) if e.code == ErrorCode::Canceled), "{error}");
    within(start);

    let start = Instant::now();
    let mut writer = test.db.write().unwrap();
    writer.limit_rules(limit);
    let check = Check { condition: slow_conditions("text"), message: None };
    writer.set_checks("texts", vec![check]).unwrap();
    assert!(is_timeout(&writer.commit().unwrap_err()));
    within(start);
}

#[test]
fn a_pattern_on_a_fixed_text_obeys_the_time() {
    let test = people("fixed-text");
    let json = serde_json::json!({ "text": slow_text() });
    let params = Params::from_json(json.as_object().unwrap(), Zone::UTC).unwrap();
    let limit = Duration::from_millis(100);
    let options = QueryOptions { params, timeout: Some(limit), ..QueryOptions::default() };
    let query = format!("people | where {}", slow_conditions("$text"));
    assert!(is_timeout(&test.db.query(&query, &options).unwrap_err()));

    // The values of the record are fixed for a trigger.
    let mut writer = test.db.write().unwrap();
    let rule = format!(
        "on update when {} do update people where id = 2 set name = 'x'",
        slow_conditions("name")
    );
    writer.set_triggers("people", vec![Trigger { name: "slow".into(), rule }]).unwrap();
    writer.commit().unwrap();
    let mut writer = test.db.write().unwrap();
    writer.limit_triggers(limit);
    let error = writer.update("people", 1, &[(0, Value::Str(slow_text().into()))]).unwrap_err();
    assert!(error.to_string().contains("time") || is_timeout(&error), "{error}");
}

#[test]
fn a_dry_run_reads_records_in_the_time_of_the_rules() {
    let test = TestDb::new("slow-dry-run");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("texts", vec![Field::new("text", Type::String)]).unwrap();
    writer.insert("texts", None, &[Value::Str(slow_text()[..1000].into())]).unwrap();
    let expression = format!("text matches '{SLOW}'");
    writer.set_computed("texts", vec![Computed { name: "slow".into(), expression }]).unwrap();
    writer.commit().unwrap();
    for is_before in [true, false] {
        let result = test.db.dry_run(|before, writer| {
            writer.limit_rules(Duration::from_millis(100));
            for _ in 0..100_000 {
                if is_before {
                    writer.full_record_before(before, "texts", 1)?;
                } else {
                    writer.full_record("texts", 1)?;
                }
            }
            Ok(())
        });
        assert!(is_timeout(&result.unwrap_err()));
    }
}

#[test]
fn a_backup_and_an_import_can_stop() {
    let test = TestDb::new("slow-backup");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("texts", vec![Field::new("text", Type::String)]).unwrap();
    let condition = format!("not text matches '{SLOW}'");
    writer.set_checks("texts", vec![Check { condition, message: None }]).unwrap();
    writer.insert("texts", None, &[Value::Str(slow_text()[..5000].into())]).unwrap();
    writer.commit().unwrap();
    let copy = test.path("copy");
    let _ = std::fs::remove_file(&copy);
    let error = test.db.backup_within(&copy, Some(Duration::ZERO), |_| Ok(())).unwrap_err();
    assert!(is_timeout(&error), "{error}");
    assert!(!copy.exists());
    test.db.backup_within(&copy, Some(Duration::from_secs(100)), |_| Ok(())).unwrap();
    std::fs::remove_file(&copy).unwrap();

    let columns = [Column { name: "text".into(), ty: Type::String }];
    let formula = RowFormula::condition(&columns, r#"text matches "a""#, Zone::UTC).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let row = [Value::Str("a".into())];
    assert!(formula.runner(Some(Arc::clone(&stop))).is_true(&row).unwrap());
    stop.store(true, Ordering::Relaxed);
    assert!(formula.runner(Some(stop)).is_true(&row).is_err());
}

#[test]
fn patterns_use_the_memory_of_the_query() {
    let test = people("pattern-memory");
    let mut writer = test.db.write().unwrap();
    let rule = r#"read people where name matches ".*" and not name matches "X.*""#.to_owned();
    writer.set_roles(vec![Role { name: "some".into(), rule }]).unwrap();
    writer.commit().unwrap();
    let options = QueryOptions { max_memory: 4 << 20, ..QueryOptions::default() };
    let all = test.db.read().unwrap();
    let access = Access { role: "some".into(), user: "me".into() };
    let some = test.db.read_as(Some(&access)).unwrap();
    let query =
        |n: usize| format!("people | where {}", vec![r#"code matches "a""#; n].join(" or "));
    assert!(all.query(&query(3), &options).is_ok());
    assert!(some.query(&query(1), &options).is_ok());
    // The patterns of the role count too, also for a linked record.
    for (view, query) in [
        (&all, query(4)),
        (&some, query(2)),
        (&some, r#"people | where boss.code matches "a" or code matches "a""#.to_owned()),
    ] {
        let error = view.query(&query, &options).unwrap_err();
        assert!(matches!(&error, Error::Input(e) if e.code == ErrorCode::QueryTooLarge), "{error}");
        assert!(error.to_string().contains("patterns"), "{error}");
    }
}

#[test]
fn a_check_can_use_a_pattern() {
    let test = people("pattern-check");
    let rule = |pattern: &str| Check {
        condition: format!("code = null or code matches \"{pattern}\""),
        message: Some("a code is DE-1".into()),
    };
    let mut writer = test.db.write().unwrap();
    writer.set_checks("people", vec![rule(r"[A-Z]{2}-\d+")]).unwrap();
    // It gives the record that breaks the rule, and nothing changes.
    let error = writer.commit().unwrap_err().to_string();
    assert!(error.contains("1 records of people break the check") && error.contains(": 3"));

    let mut writer = test.db.write().unwrap();
    writer.set_checks("people", vec![rule(r"([A-Z]{2}-|\\)[\dd]+")]).unwrap();
    writer.commit().unwrap();
    let save = |code: &str| {
        let mut writer = test.db.write().unwrap();
        writer.update("people", 1, &[(1, Value::Str(code.into()))])?;
        writer.commit()
    };
    save("DE-77").unwrap();
    for wrong in ["DE77", "de-77", "DE-77 ", "DE-٣"] {
        assert!(save(wrong).unwrap_err().to_string().contains("a code is DE-1"), "{wrong}");
    }
    assert!(save(&"a".repeat(70_000)).is_err());
    test.db.check().unwrap();
}

#[test]
fn a_role_hides_a_record_that_nobody_can_test() {
    let test = people("pattern-role");
    let mut writer = test.db.write().unwrap();
    // The text is too long for a pattern, and `not` must not show the record.
    writer.update("people", 4, &[(0, Value::Str("x".repeat(70_000).into()))]).unwrap();
    let rule = r#"read people where not name matches "A.*""#.to_owned();
    writer.set_roles(vec![Role { name: "some".into(), rule }]).unwrap();
    writer.commit().unwrap();
    let access = Access { role: "some".into(), user: "me".into() };
    for zone in [None, Some(Zone::find("Asia/Tokyo").unwrap())] {
        let options = QueryOptions { zone, ..QueryOptions::default() };
        let snapshot = test.db.read_as(Some(&access)).unwrap();
        let rows = snapshot.query("people | select id", &options).unwrap().rows;
        assert_eq!(rows, [[Value::Int(2)], [Value::Int(3)]]);
        // Its own pattern never sees a hidden record, so it gives no error.
        let rows = snapshot.query(r#"people | where name matches ".*""#, &options).unwrap().rows;
        assert_eq!(rows.len(), 2);
    }
}

#[test]
fn an_error_names_the_complete_limit() {
    let test = TestDb::new("named-limit");
    let limit = Duration::from_millis(1);
    let started = Some(Instant::now());
    std::thread::sleep(2 * limit);
    let options = QueryOptions { timeout: Some(limit), started, ..QueryOptions::default() };
    let mut writer = test.db.write().unwrap();
    writer.create_collection("a", vec![Field::new("s", Type::String)]).unwrap();
    writer.insert("a", None, &[Value::Str("a".into())]).unwrap();
    writer.commit().unwrap();
    let error = test.db.query("a | where s matches 'a'", &options).unwrap_err().to_string();
    assert!(error.contains("more than 1ms"), "{error}");
}

/// The patterns in the default values of new collections count too.
#[test]
fn new_collections_have_a_time_for_their_patterns() {
    let test = TestDb::new("slow-defaults");
    let mut writer = test.db.write().unwrap();
    writer.limit_rules(Duration::from_millis(1));
    let default = format!("text matches '{SLOW}'");
    let result = (0..500).try_for_each(|i| {
        let fits = Field::new("fits", Type::Bool).default_expression(&default);
        writer.create_collection(&format!("c{i}"), vec![Field::new("text", Type::String), fits])
    });
    assert!(is_timeout(&result.unwrap_err()));
    drop(writer);
    assert!(test.db.read().unwrap().catalog().collections.is_empty());
}

fn is_timeout(error: &Error) -> bool {
    matches!(error, Error::Input(error) if error.code == ErrorCode::QueryTimeout)
}

#[test]
fn slow_rules_have_a_time_limit() {
    let test = TestDb::new("slow-rules");
    let limit = Duration::from_millis(200);
    let mut writer = test.db.write().unwrap();
    writer.create_collection("texts", vec![Field::new("text", Type::String)]).unwrap();
    let text = Value::Str(slow_text().into());
    for _ in 0..100 {
        writer.insert("texts", None, std::slice::from_ref(&text)).unwrap();
    }
    writer.commit().unwrap();
    let check = || Check { condition: format!("not text matches '{SLOW}'"), message: None };

    // A new check reads all records, and other writers wait for it.
    let start = Instant::now();
    let mut writer = test.db.write().unwrap();
    writer.limit_rules(limit);
    writer.set_checks("texts", vec![check()]).unwrap();
    let error = writer.commit().unwrap_err();
    assert!(is_timeout(&error) && error.to_string().contains("the rules of this change"));
    assert!(start.elapsed() < limit + Duration::from_secs(20), "{:?}", start.elapsed());
    assert!(test.db.read().unwrap().catalog().collections[0].checks.is_empty());

    let mut writer = test.db.write().unwrap();
    writer.create_collection("new", vec![Field::new("text", Type::String)]).unwrap();
    writer.set_checks("new", vec![check()]).unwrap();
    let expression = format!("text matches '{SLOW}'");
    writer.set_computed("new", vec![Computed { name: "slow".into(), expression }]).unwrap();
    writer.commit().unwrap();
    // All records of a change share the time.
    let mut writer = test.db.write().unwrap();
    writer.limit_rules(limit);
    let mut insert = || writer.insert("new", None, std::slice::from_ref(&text));
    let error = (0..100).find_map(|_| insert().err()).unwrap();
    assert!(is_timeout(&error), "{error}");
    drop(writer);

    // A role that has no time must not hide a record as if it did not fit.
    let mut writer = test.db.write().unwrap();
    let rule = format!("read texts where not text matches '{SLOW}'");
    writer.set_roles(vec![Role { name: "some".into(), rule }]).unwrap();
    writer.commit().unwrap();
    let access = Access { role: "some".into(), user: "me".into() };
    let options = QueryOptions { timeout: Some(limit), ..QueryOptions::default() };
    let view = test.db.read_as(Some(&access)).unwrap();
    assert!(is_timeout(&view.query("texts | agg count()", &options).unwrap_err()));
}

#[test]
fn a_trigger_can_use_a_pattern() {
    let test = people("pattern-trigger");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("log", vec![Field::new("text", Type::String)]).unwrap();
    let rule = r#"on update when code matches "[A-Z]{2}-\d+" do insert log { text: code }"#;
    let trigger = Trigger { name: "note".into(), rule: rule.into() };
    writer.set_triggers("people", vec![trigger]).unwrap();
    writer.commit().unwrap();
    let mut writer = test.db.write().unwrap();
    for code in ["DE-7", "none", "FR-8"] {
        writer.update("people", 1, &[(1, Value::Str(code.into()))]).unwrap();
    }
    writer.commit().unwrap();
    let rows = test.db.query("log | sort id | select text", &QueryOptions::default()).unwrap().rows;
    assert_eq!(rows, [[Value::Str("DE-7".into())], [Value::Str("FR-8".into())]]);
}

#[test]
fn the_rules_of_a_collection_and_a_role_have_a_limit_for_patterns() {
    let test = people("pattern-count");
    let check = Check { condition: r#"not code matches "x""#.into(), message: None };
    let mut writer = test.db.write().unwrap();
    writer.set_checks("people", vec![check.clone(); 20]).unwrap();
    assert!(writer.set_checks("people", vec![check; 21]).is_err());
    let expression = r#"code matches "y""#.to_owned();
    let computed = vec![Computed { name: "y".into(), expression }];
    let error = writer.set_computed("people", computed).unwrap_err().to_string();
    assert!(error.contains("the rules of people can have at most 20 patterns"), "{error}");
    let rule = vec![r#"code matches "x""#; 21].join(" or ");
    let role = Role { name: "some".into(), rule: format!("read people where {rule}") };
    assert!(writer.set_roles(vec![role]).is_err());
    writer.commit().unwrap();
}

/// The default values of fields that come later follow the same limits as those of a new collection.
#[test]
fn new_fields_have_the_limits_for_patterns() {
    let test = people("pattern-fields");
    let add = |defaults: usize, pattern: &str, time: Duration| {
        let default = format!("name matches '{pattern}'");
        let field = |i| Field::new(format!("f{i}"), Type::Bool).default_expression(&default);
        test.db.change_alone(|writer| {
            writer.limit_rules(time);
            let fields = (0..defaults).map(field).collect();
            writer.add_fields("people", fields, &Map::new()).map(drop)
        })
    };
    let long = Duration::from_secs(60);
    let error = add(21, "A.*", long).unwrap_err().to_string();
    assert!(error.contains("the rules of people can have at most 20 patterns"), "{error}");
    assert!(is_timeout(&add(20, SLOW, Duration::from_nanos(1)).unwrap_err()));
    add(20, "A.*", long).unwrap();
    let mut writer = test.db.write().unwrap();
    writer
        .insert_json("people", serde_json::json!({ "name": "Ada" }).as_object().unwrap())
        .unwrap();
    writer.commit().unwrap();
    assert_eq!(test.rows("people | where f19 | agg count()"), "[[1]]");
    test.db.check().unwrap();
}

/// The rules of one change keep at most 40 patterns.
#[test]
fn a_change_uses_the_rules_of_many_collections() {
    let test = TestDb::new("many-patterns");
    let mut writer = test.db.write().unwrap();
    let many = |n: usize| vec![r#"text matches "[a-z]+""#; n].join(" and ");
    let texts = || vec![Field::new("text", Type::String)];
    let text = [Value::Str("abc".into())];
    for i in 0..20 {
        let name = format!("c{i}");
        writer.create_collection(&name, texts()).unwrap();
        let check = Check { condition: many(20), message: None };
        writer.set_checks(&name, vec![check]).unwrap();
    }
    writer.commit().unwrap();
    // The patterns of a collection go away when another one needs the place.
    let mut writer = test.db.write().unwrap();
    for i in (0..20).chain(0..20) {
        writer.insert(&format!("c{i}"), None, &text).unwrap();
        assert!(writer.insert(&format!("c{i}"), None, &[Value::Str("1".into())]).is_err());
    }
    writer.commit().unwrap();

    // The triggers of a chain are all in use, also those of the other collections.
    let mut writer = test.db.write().unwrap();
    for i in 0..4 {
        writer.create_collection(&format!("t{i}"), texts()).unwrap();
    }
    for i in 0..3 {
        let condition = many(15).replace("text", "new.text");
        let rule = format!("on insert when {condition} do insert t{} {{ text: new.text }}", i + 1);
        let trigger = Trigger { name: "next".into(), rule };
        writer.set_triggers(&format!("t{i}"), vec![trigger]).unwrap();
    }
    writer.commit().unwrap();
    let mut writer = test.db.write().unwrap();
    writer.insert("t1", None, &text).unwrap();
    writer.commit().unwrap();
    let mut writer = test.db.write().unwrap();
    let error = writer.insert("t0", None, &text).unwrap_err().to_string();
    assert!(error.contains("more than 40 patterns at once"), "{error}");
}

#[test]
fn a_new_name_is_not_a_word_of_the_language() {
    let test = TestDb::new("word-names");
    let mut writer = test.db.write().unwrap();
    for name in ["True", "FALSE", "Null", "NOT", "And", "oR", "In", "Contains", "Desc", "true"] {
        let error = writer.create_collection("t", vec![Field::new(name, Type::Int)]).unwrap_err();
        assert!(error.to_string().contains("reserved"), "{name}: {error}");
        assert!(
            writer.create_collection(name, vec![Field::new("a", Type::Int)]).is_err(),
            "{name}"
        );
    }
    writer.create_collection("later", vec![Field::new("a", Type::Int)]).unwrap();
    for name in ["True", "NOT", "And", "oR", "In", "Contains", "Starts_With", "Desc", "id"] {
        let computed = Computed { name: name.into(), expression: "a + 1".into() };
        let errors = [
            writer.add_fields("later", vec![Field::new(name, Type::Int)], &Map::new()).unwrap_err(),
            writer.set_computed("later", vec![computed]).unwrap_err(),
        ];
        for error in errors {
            assert!(error.to_string().contains("reserved"), "{name}: {error}");
        }
    }
    for name in ["select", "From", "SELECT"] {
        let error = writer.create_collection(name, vec![Field::new("a", Type::Int)]).unwrap_err();
        assert!(error.to_string().contains("reserved"), "{name}: {error}");
    }
    // Each other word works as a field.
    let names = ["Matches", "matches", "asc", "ID", "where", "select", "sum", "today", "has", "as"];
    let fields = names.map(|name| Field::new(name, Type::Int)).to_vec();
    writer.create_collection("t", fields).unwrap();
    let values: Vec<_> = (1..=names.len() as i64).map(Value::Int).collect();
    writer.insert("t", None, &values).unwrap();
    writer.commit().unwrap();
    for (i, name) in names.iter().enumerate() {
        let query = format!("t | where {name} = {} | sort {name} desc | select {name}", i + 1);
        let rows = test.db.query(&query, &QueryOptions::default()).unwrap().rows;
        assert_eq!(rows, [[Value::Int(i as i64 + 1)]], "{query}");
    }
}

#[test]
fn a_trial_tells_which_values_break_a_pattern() {
    let test = people("pattern-trial");
    let options = QueryOptions::default();
    let pattern = Pattern::new(r"[A-Z]{2}-\d").unwrap();
    let view = test.db.read().unwrap();
    let trial = view.try_pattern("people", "code", &pattern, 10, &options).unwrap();
    assert_eq!((trial.fits, trial.breaks, trial.empty), (1, 2, 1));
    let found: Vec<_> = trial.examples.iter().map(|e| (e.id, &*e.value, e.fit)).collect();
    assert_eq!(found, [(2, "FR-22", Fit::StopsAt(4)), (3, r"\d", Fit::StopsAt(0))]);
    let trial = view.try_pattern("people", "size", &pattern, 1, &options).unwrap();
    assert_eq!((trial.breaks, trial.examples.len()), (4, 1));
    assert!(view.try_pattern("people", "boss", &pattern, 1, &options).is_err());
    assert!(view.try_pattern("people", "name | take 1", &pattern, 1, &options).is_err());
    // A client with a role gets only its records.
    let mut writer = test.db.write().unwrap();
    let rule = r#"read people where size = "small""#.to_owned();
    writer.set_roles(vec![Role { name: "some".into(), rule }]).unwrap();
    writer.commit().unwrap();
    let access = Access { role: "some".into(), user: "me".into() };
    let view = test.db.read_as(Some(&access)).unwrap();
    let trial = view.try_pattern("people", "code", &pattern, 10, &options).unwrap();
    assert_eq!((trial.fits, trial.breaks, trial.empty), (1, 0, 1));
}

#[test]
fn the_condition_of_a_pattern_means_the_same_pattern() {
    let test = people("pattern-condition");
    let mut writer = test.db.write().unwrap();
    writer.set_checks("people", Vec::new()).unwrap();
    for (pattern, value) in [
        (r"[A-Z]{2}-\d+", "DE-1"),
        (r#"a"b"#, r#"a"b"#),
        (r#"a"b'c"#, r#"a"b'c"#),
        (r#"'\"\\"#, r#"'"\"#),
        (r"\\", r"\"),
        (r#"'\\""#, r#"'\""#),
    ] {
        let built = Pattern::new(pattern).unwrap();
        assert!(built.fits(value).unwrap(), "{pattern}");
        let condition = built.condition("code", false);
        writer.set_checks("people", vec![Check { condition, message: None }]).unwrap();
        writer.update("people", 1, &[(1, Value::Str(value.into()))]).unwrap();
        assert!(writer.update("people", 1, &[(1, Value::Str("other".into()))]).is_err());
        writer.update("people", 1, &[(1, Value::Null)]).unwrap();
    }
    assert_eq!(Pattern::new("a").unwrap().condition("code", true), r#"code matches "a""#);
}
