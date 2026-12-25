//! New fields in a collection that has records already.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use common::TestDb;
use lobster_core::{
    Access, AddedFields, Check, Computed, Database, Error, ErrorCode, Field, History, QueryOptions,
    Result, Role, Rules, Schedule, Trigger, Type, Writer,
};
use lobster_store::Storage;
use serde_json::{Map, Value as Json, json};

fn object(value: Json) -> Map<String, Json> {
    let Json::Object(object) = value else { panic!("not an object") };
    object
}

fn field(name: &str, ty: &str) -> Field {
    Field::new(name, ty.parse().unwrap())
}

fn add(test: &TestDb, collection: &str, fields: &[Field], fill: Json) -> Result<AddedFields> {
    let fill = object(fill);
    test.db.change_alone(|w| w.add_fields(collection, fields.to_vec(), &fill))
}

fn insert(test: &TestDb, collection: &str, record: Json) -> Result<u64> {
    let record = object(record);
    test.db.change_alone(|w| w.insert_json(collection, &record))
}

fn input(error: Error) -> (ErrorCode, String) {
    match error {
        Error::Input(error) => (error.code, error.to_string()),
        other => panic!("{other}"),
    }
}

/// Three customers and two orders, with a history.
fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change_alone(|w| {
            w.set_history(Some(History { days: None }))?;
            w.create_collection("customers", vec![field("name", "string")])?;
            let orders = vec![field("customer", "link customers"), field("total", "int")];
            w.create_collection("orders", orders)
        })
        .unwrap();
    for name in ["Ada", "Bo", "Cy"] {
        insert(&test, "customers", json!({ "name": name })).unwrap();
    }
    for total in [10, 20] {
        insert(&test, "orders", json!({ "customer": 1, "total": total })).unwrap();
    }
    test
}

fn last(test: &TestDb) -> u64 {
    test.db.read().unwrap().changes(None, 1).unwrap()[0].number
}

#[test]
fn without_a_fill_the_records_have_null() {
    let test = shop("add-null");
    let mut plan = field("plan", "string");
    plan.default = Some(json!("free"));
    let added = add(&test, "customers", &[plan, field("age", "int").indexed()], json!({})).unwrap();
    assert_eq!(added.fields, [("plan".to_owned(), 0), ("age".to_owned(), 0)]);
    assert!(added.second_links.is_empty());
    assert_eq!(
        test.rows("customers"),
        r#"[[1,"Ada",null,null],[2,"Bo",null,null],[3,"Cy",null,null]]"#
    );
    // The default is for new records, and the index has the old ones too.
    insert(&test, "customers", json!({ "name": "Di", "age": 40 })).unwrap();
    assert_eq!(test.rows("customers | where plan = \"free\" | select name"), r#"[["Di"]]"#);
    assert_eq!(test.rows("customers | where age = null | agg count()"), "[[3]]");
    test.db.check().unwrap();
}

#[test]
fn a_fill_gives_each_record_the_value() {
    let test = shop("add-fill");
    let fields = [
        field("country", "string").required().indexed(),
        field("since", "date"),
        field("limit", "money EUR"),
        field("state", "choice [new, old]"),
        field("friend", "link customers"),
    ];
    let fill = json!({
        "country": "DE", "since": "today()", "limit": "1.50", "state": "old", "friend": 2
    });
    let added = add(&test, "customers", &fields, fill).unwrap();
    assert!(added.fields.iter().all(|(_, filled)| *filled == 3), "{added:?}");
    assert_eq!(
        test.rows("customers | where country = \"DE\" and since = today() | select limit, state"),
        r#"[[1.5,"old"],[1.5,"old"],[1.5,"old"]]"#
    );
    assert_eq!(test.rows("customers | where friend = 2 | agg count()"), "[[3]]");
    test.db.check().unwrap();
}

#[test]
fn a_later_change_of_the_same_transaction_uses_the_field() {
    let test = shop("add-same");
    test.db
        .change_alone(|w| {
            w.add_fields("customers", vec![field("vip", "bool")], &Map::new())?;
            w.update_json("customers", 2, &object(json!({ "vip": true })))
        })
        .unwrap();
    assert_eq!(test.rows("customers | where vip | select name"), r#"[["Bo"]]"#);
}

#[test]
fn a_wrong_field_or_fill_saves_nothing() {
    let test = shop("add-errors");
    test.db
        .change_alone(|w| {
            let double = Computed { name: "double".into(), expression: "total * 2".into() };
            w.set_computed("orders", vec![double])
        })
        .unwrap();
    let before = test.db.read().unwrap().catalog().collections.clone();
    let mut auto = field("no", "string");
    auto.auto = Some("{0000}".into());
    let text = || field("a", "string");
    for (fields, fill, code, part) in [
        (vec![], json!({}), ErrorCode::InvalidInput, "no field"),
        (vec![text().required()], json!({}), ErrorCode::Required, "2 records"),
        (vec![text().unique()], json!({"a": "x"}), ErrorCode::InvalidValue, "unique"),
        (vec![field("a", "link customers")], json!({"a": 99}), ErrorCode::BrokenLink, "99"),
        (vec![auto], json!({"no": "0001"}), ErrorCode::InvalidValue, "automatic"),
        (vec![field("a", "json")], json!({"a": 1}), ErrorCode::InvalidValue, "json"),
        (vec![field("a", "file")], json!({"a": "x"}), ErrorCode::InvalidValue, "file"),
        (vec![text()], json!({"a": null}), ErrorCode::InvalidValue, "null"),
        (vec![text()], json!({"b": "x"}), ErrorCode::UnknownName, "'b'"),
        (vec![field("a", "int")], json!({"a": "x"}), ErrorCode::InvalidValue, "'a'"),
        (vec![field("total", "int")], json!({}), ErrorCode::InvalidInput, "already"),
        (vec![field("double", "int")], json!({}), ErrorCode::InvalidInput, "already"),
        (vec![text(), text()], json!({}), ErrorCode::InvalidInput, "a"),
        (vec![field("a", "link nobody")], json!({}), ErrorCode::UnknownName, "nobody"),
    ] {
        let (found, message) = input(add(&test, "orders", &fields, fill.clone()).unwrap_err());
        assert!(message.contains(part), "{fields:?} {fill}: {message}");
        assert_eq!(found, code, "{fields:?} {fill}: {message}");
        assert_eq!(test.db.read().unwrap().catalog().collections, before);
    }
    assert!(add(&test, "nobody", &[text()], json!({})).is_err());
    test.db.check().unwrap();
}

#[test]
fn some_names_are_refused_in_each_letter_case() {
    let test = shop("add-names");
    for name in ["true", "True", "FALSE", "null", "Null", "not", "NOT", "id", "a b", ""] {
        let refused = [
            add(&test, "customers", &[Field::new(name, Type::Int)], json!({})).map(drop),
            test.db.change_alone(|w| w.create_collection(name, vec![field("a", "int")])),
            test.db.change_alone(|w| {
                let computed = Computed { name: name.into(), expression: "total + 1".into() };
                w.set_computed("orders", vec![computed])
            }),
        ];
        for (i, result) in refused.into_iter().enumerate() {
            assert!(result.is_err(), "{name}, {i}");
        }
    }
    for name in ["old", "new"] {
        assert!(add(&test, "orders", &[field(name, "link customers")], json!({})).is_err());
        add(&test, "orders", &[field(name, "int")], json!({})).unwrap();
    }
    for name in ["count", "me", "today", "now", "has", "where", "set"] {
        add(&test, "customers", &[field(name, "int")], json!({ name: 7 }))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(test.rows(&format!("customers | where {name} = 7 | agg count()")), "[[3]]");
    }
    test.db.check().unwrap();
}

#[test]
fn a_collection_has_at_most_1000_fields() {
    let test = shop("add-many");
    let some = |from: usize, count: usize| -> Vec<Field> {
        (from..from + count).map(|i| field(&format!("f{i}"), "int")).collect()
    };
    add(&test, "customers", &some(0, 999), json!({})).unwrap();
    let (_, message) = input(add(&test, "customers", &some(999, 1), json!({})).unwrap_err());
    assert!(message.contains("1000") || message.contains("1,000"), "{message}");
    test.db.check().unwrap();
}

#[test]
fn a_fill_starts_no_trigger_and_must_pass_the_checks() {
    let test = shop("add-trigger");
    test.db
        .change_alone(|w| {
            w.create_collection("log", vec![field("n", "int")])?;
            let rule = "on update do insert log { n: 1 }".to_owned();
            w.set_triggers("customers", vec![Trigger { name: "log".into(), rule }])?;
            let check = Check { condition: "total < 100".into(), message: None };
            w.set_checks("orders", vec![check])
        })
        .unwrap();
    add(&test, "customers", &[field("a", "int")], json!({ "a": 1 })).unwrap();
    assert_eq!(test.rows("log"), "[]");

    let result = test.db.change_alone(|w| {
        w.add_fields("orders", vec![field("part", "int")], &object(json!({ "part": 5 })))?;
        let check = Check { condition: "part < 5".into(), message: None };
        w.set_checks("orders", vec![check])
    });
    let (_, message) = input(result.unwrap_err());
    assert!(message.contains("break the check 'part < 5'"), "{message}");
    assert_eq!(test.rows("orders | select id, total"), "[[1,10],[2,20]]");
    test.db.check().unwrap();
}

#[test]
fn a_required_field_must_not_break_a_rule_that_adds_records() {
    let test = shop("add-required");
    test.db
        .change_alone(|w| {
            w.create_collection("log", vec![field("n", "int")])?;
            let rule = "on update do insert log { n: 1 }".to_owned();
            w.set_triggers("customers", vec![Trigger { name: "copy".into(), rule }])
        })
        .unwrap();
    let must = field("who", "string").required();
    let (_, message) =
        input(add(&test, "log", std::slice::from_ref(&must), json!({})).unwrap_err());
    assert!(message.contains("the trigger 'copy' of customers"), "{message}");
    let mut with_default = must;
    with_default.default = Some(json!("nobody"));
    add(&test, "log", &[with_default], json!({})).unwrap();

    // `set_rules` has the same check, and a scheduled action counts too.
    add(&test, "log", &[field("why", "string")], json!({})).unwrap();
    test.db.change_alone(|w| w.set_triggers("customers", Vec::new())).unwrap();
    let required = Rules { required: true, ..Rules::default() };
    let rule = "every day at 09:00 do insert log { n: 2 }".to_owned();
    let daily = Schedule { name: "daily".into(), rule };
    test.db.change_alone(|w| w.set_schedules(vec![daily.clone()])).unwrap();
    let result = test.db.change_alone(|w| w.set_rules("log", "why", required.clone()));
    let (_, message) = input(result.unwrap_err());
    assert!(message.contains("the scheduled action 'daily'"), "{message}");
    // The rule can change in the same transaction.
    test.db
        .change_alone(|w| {
            w.set_rules("log", "why", required.clone())?;
            w.set_schedules(Vec::new())
        })
        .unwrap();
    test.db.check().unwrap();
}

#[test]
fn a_second_link_is_named_and_must_not_break_a_rule() {
    let test = shop("add-links");
    let link = |name: &str| field(name, "link customers");
    let added = add(&test, "orders", &[link("billed_to")], json!({})).unwrap();
    let second = &added.second_links[0];
    assert_eq!((second.field.as_str(), second.target.as_str()), ("billed_to", "customers"));
    assert_eq!(second.instead, "has(orders.customer)");
    let query = format!("customers | where {} | select name", second.instead);
    assert_eq!(test.rows(&query), r#"[["Ada"]]"#);
    assert!(add(&test, "orders", &[link("third")], json!({})).unwrap().second_links.is_empty());

    // Without a link before, no query with has() can stop to work.
    let both = [field("first", "link orders"), field("latest", "link orders")];
    assert!(add(&test, "customers", &both, json!({})).unwrap().second_links.is_empty());

    let test = shop("add-links-rule");
    let rule = "on delete do update customers where has(orders) set name = \"buyer\"".into();
    let trigger = Trigger { name: "buyers".into(), rule };
    test.db.change_alone(|w| w.set_triggers("customers", vec![trigger.clone()])).unwrap();
    let error = add(&test, "orders", &[link("billed_to")], json!({})).unwrap_err();
    assert!(error.to_string().contains("buyers"), "{error}");
    assert_eq!(test.db.read().unwrap().catalog().collection("orders").unwrap().fields.len(), 2);
}

#[test]
fn a_client_with_a_role_learns_nothing_from_the_refusal() {
    let test = shop("add-role");
    let role = Role { name: "sales".into(), rule: "write orders".into() };
    test.db.change_alone(|w| w.set_roles(vec![role.clone()])).unwrap();
    let refused = ["orders", "customers", "nobody"].map(|collection| {
        let result = test.db.change_alone(|w| {
            w.limit_to(&Access { role: "sales".into(), user: "anna".into() })?;
            w.add_fields(collection, vec![field("total", "int")], &Map::new())
        });
        input(result.unwrap_err())
    });
    assert_eq!(refused[0].0, ErrorCode::NotAllowed);
    assert!(refused.iter().all(|error| *error == refused[0]), "{refused:?}");
}

#[test]
fn an_earlier_time_has_null_and_an_undo_keeps_the_field() {
    let test = shop("add-history");
    let update = |id: u64, record: Json| {
        let record = object(record);
        test.db.change_alone(|w| w.update_json("customers", id, &record)).unwrap();
        last(&test)
    };
    let undo = |number: u64| test.db.change_alone(|w| w.undo(number).map(drop));
    let renamed = update(1, json!({ "name": "Eve" }));
    test.db.change_alone(|w| w.delete("customers", 3)).unwrap();
    let deleted = last(&test);
    add(&test, "customers", &[field("age", "int")], json!({ "age": 5 })).unwrap();
    let added = last(&test);
    assert_eq!(
        test.rows(&format!("customers as of change {deleted}")),
        r#"[[1,"Eve",null],[2,"Bo",null]]"#
    );
    assert_eq!(test.rows("customers"), r#"[[1,"Eve",5],[2,"Bo",5]]"#);

    let (_, message) = input(undo(added).unwrap_err());
    assert!(message.contains("customers"), "{message}");
    undo(deleted).unwrap();
    assert_eq!(test.rows("customers | where id = 3"), r#"[[3,"Cy",null]]"#);
    // The fill is a later change of this record, so its older update stays.
    assert!(undo(renamed).is_err());
    test.db.check().unwrap();
}

#[test]
fn an_undo_of_a_delete_fails_when_the_new_field_is_required() {
    let test = shop("add-undo-required");
    test.db.change_alone(|w| w.delete("customers", 3)).unwrap();
    let deleted = last(&test);
    add(&test, "customers", &[field("age", "int").required()], json!({ "age": 5 })).unwrap();
    let error = test.db.change_alone(|w| w.undo(deleted).map(drop)).unwrap_err();
    let (code, message) = input(error);
    assert_eq!(code, ErrorCode::Required);
    assert!(message.contains("age") && message.contains("the schema changed"), "{message}");
}

#[test]
fn an_undo_tells_that_a_new_field_stays() {
    let test = shop("add-undo-mixed");
    let renamed = object(json!({ "name": "Eve" }));
    let update = |w: &mut Writer<'_>| w.update_json("customers", 1, &renamed);
    test.db.change_alone(update).unwrap();
    let only_records = last(&test);
    assert!(!test.db.change_alone(|w| w.undo(only_records)).unwrap().keeps_schema);

    test.db
        .change_alone(|w| {
            w.add_fields("customers", vec![field("age", "int")], &Map::new())?;
            w.update_json("customers", 1, &object(json!({ "name": "Eve", "age": 5 })))
        })
        .unwrap();
    let mixed = last(&test);
    let undone = test.db.change_alone(|w| w.undo(mixed)).unwrap();
    assert!(undone.keeps_schema);
    assert_eq!(undone.records, [("customers".to_owned(), 1)]);
    assert_eq!(test.rows("customers | where id = 1"), r#"[[1,"Ada",null]]"#);
    test.db.check().unwrap();

    // With the record first, its earlier state is from before the field.
    test.db
        .change_alone(|w| {
            w.update_json("customers", 2, &renamed)?;
            w.add_fields("customers", vec![field("size", "int")], &Map::new()).map(drop)
        })
        .unwrap();
    let (_, message) = input(test.db.change_alone(|w| w.undo(last(&test))).unwrap_err());
    assert!(message.contains("changed the schema"), "{message}");
}

/// A deleted record cannot take a number that another record has now.
#[test]
fn an_undo_of_a_delete_never_uses_a_number_again() {
    let test = shop("add-undo-number");
    let sixth = object(json!({ "name": "C-6" }));
    test.db.change_alone(|w| w.update_json("customers", 2, &sixth)).unwrap();
    let seventh = insert(&test, "customers", json!({ "name": "C-7" })).unwrap();
    test.db.change_alone(|w| w.delete("customers", seventh)).unwrap();
    let deleted = last(&test);
    // The numbers go on after the highest one of the records, so the next record gets the deleted text.
    test.db.change_alone(|w| w.set_numbers("customers", "name", Some("C-{0}"))).unwrap();
    insert(&test, "customers", json!({})).unwrap();
    assert_eq!(test.rows("customers | where name = \"C-7\" | select id"), "[[5]]");
    let (_, message) = input(test.db.change_alone(|w| w.undo(deleted)).unwrap_err());
    assert!(message.contains("automatically"), "{message}");
    assert_eq!(test.rows("customers | where name = \"C-7\" | select id"), "[[5]]");
    test.db.check().unwrap();
}

#[test]
fn an_undo_works_when_the_field_came_without_a_fill() {
    let test = shop("add-undo-null");
    let name = object(json!({ "name": "Eve" }));
    test.db.change_alone(|w| w.update_json("customers", 1, &name)).unwrap();
    let renamed = last(&test);
    let mut number = field("no", "string");
    number.auto = Some("{0000}".into());
    test.db.change_alone(|w| w.delete("customers", 3)).unwrap();
    let deleted = last(&test);
    add(&test, "customers", &[number, field("age", "int")], json!({})).unwrap();
    assert!(test.db.change_alone(|w| w.undo(last(&test)).map(drop)).is_err());
    // The record comes back without a number, and the next one gets the first number.
    test.db.change_alone(|w| w.undo(deleted).map(drop)).unwrap();
    test.db.change_alone(|w| w.undo(renamed).map(drop)).unwrap();
    insert(&test, "customers", json!({ "name": "Di" })).unwrap();
    assert_eq!(
        test.rows("customers | select name, no"),
        r#"[["Ada",null],["Bo",null],["Cy",null],["Di","0001"]]"#
    );
    test.db.check().unwrap();
}

#[test]
fn a_large_fill_or_index_stops_at_the_limit_and_saves_nothing() {
    let test = TestDb::new("add-limits");
    test.db
        .change_alone(|w| {
            w.create_collection("items", vec![field("text", "string")])?;
            let item = object(json!({ "text": "x".repeat(1000) }));
            (0..5000).try_for_each(|_| w.insert_json("items", &item).map(drop))
        })
        .unwrap();
    let fill = object(json!({ "a": 1 }));
    let run = |w: &mut Writer<'_>, indexed: bool| {
        let (field, fill) = if indexed {
            (field("a", "int").indexed(), Map::new())
        } else {
            (field("a", "int"), fill.clone())
        };
        w.add_fields("items", vec![field], &fill).map(drop)
    };
    for indexed in [false, true] {
        for memory in [false, true] {
            let limit = |w: &mut Writer<'_>| {
                if memory { w.limit_memory(4 << 10) } else { w.limit_work(1 << 20, None) }
            };
            let real = test.db.change_alone(|w| {
                limit(w);
                run(w, indexed)
            });
            let dry = test.db.dry_run(|_, w| {
                limit(w);
                run(w, indexed)
            });
            for result in [real, dry] {
                let case = format!("indexed: {indexed}, memory: {memory}");
                let (code, message) = input(result.expect_err(&case));
                assert_eq!(code, ErrorCode::WriteTooLarge, "{message}");
                assert_eq!(message.contains("without fill"), !indexed, "{message}");
            }
            assert_eq!(test.rows("items | where id = 1 | select id"), "[[1]]");
            let count = test.db.read().unwrap().catalog().collection("items").unwrap().fields.len();
            assert_eq!(count, 1);
        }
    }
    // An index keeps a value one time with a list of its ids, so 5,000 empty values need a few pages.
    test.db
        .dry_run(|_, w| {
            w.limit_memory(20 << 10);
            run(w, true)
        })
        .unwrap();
    // A client that goes away stops the pass too.
    for indexed in [false, true] {
        let gone = Arc::new(AtomicBool::new(true));
        let result = test.db.change_alone(|w| {
            w.stop_when(&[Arc::clone(&gone)]);
            run(w, indexed)
        });
        assert_eq!(input(result.unwrap_err()).0, ErrorCode::Canceled);
    }
    // Without a fill and an index, the size of the collection does not matter.
    test.db
        .change_alone(|w| {
            w.limit_work(1 << 10, None);
            w.add_fields("items", vec![field("b", "int")], &Map::new())
        })
        .unwrap();
    test.db.check().unwrap();
}

#[test]
fn an_old_file_gets_each_type() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/release-0.1.0.lobster");
    let test = TestDb::new("add-old");
    let path = test.path("shop.lobster");
    fs::copy(old, &path).unwrap();
    let db = Database::open(&path).unwrap();
    let name = db.read().unwrap().catalog().collections[0].name.clone();
    let types = [
        ("string", json!("a")),
        ("int", json!(1)),
        ("float", json!(1.5)),
        ("decimal", json!("1.5")),
        ("money EUR", json!("1.50")),
        ("bool", json!(true)),
        ("date", json!("2026-12-25")),
        ("timestamp", json!("now()")),
        ("choice [a, b]", json!("b")),
        ("json", Json::Null),
        ("file", Json::Null),
    ];
    for (i, (ty, value)) in types.iter().enumerate() {
        for (kind, is_filled) in [("n", false), ("f", !value.is_null())] {
            let field = field(&format!("{kind}{i}_new"), ty);
            let fill = if is_filled { object(json!({ &field.name: value })) } else { Map::new() };
            db.change_alone(|w| w.add_fields(&name, vec![field.clone()], &fill))
                .unwrap_or_else(|error| panic!("{ty}: {error}"));
        }
    }
    db.check().unwrap();
    let rows = |db: &Database| db.query(&name, &QueryOptions::default()).unwrap().into_json();
    let only_rows = |json: String| json.split(",\"stats\"").next().unwrap().to_owned();
    let before = only_rows(rows(&db));
    let copy = test.path("copy.lobster");
    db.backup(&copy).unwrap();
    drop(db);
    Database::upgrade(&path).unwrap();
    for path in [&path, &copy] {
        let db = Database::open(path).unwrap();
        db.check().unwrap();
        assert_eq!(only_rows(rows(&db)), before);
    }
}

/// The bytes of the file, and each write with its offset.
type Writes = (Vec<u8>, Vec<(u64, Vec<u8>)>);

/// Keeps all writes, so the test can stop after each of them.
#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Writes>>);

fn put(bytes: &mut Vec<u8>, buf: &[u8], offset: u64) {
    let (start, end) = (offset as usize, offset as usize + buf.len());
    if bytes.len() < end {
        bytes.resize(end, 0);
    }
    bytes[start..end].copy_from_slice(buf);
}

impl Storage for Journal {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.lock().unwrap().0.len() as u64)
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let (state, start) = (self.0.lock().unwrap(), offset as usize);
        let part = state.0.get(start..start + buf.len()).ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(part);
        Ok(())
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        put(&mut state.0, buf, offset);
        state.1.push((offset, buf.to_vec()));
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_crash_leaves_all_of_the_change_or_nothing() {
    let journal = Journal::default();
    let db = Database::create_in(Box::new(journal.clone())).unwrap();
    db.change_alone(|w| {
        w.set_history(Some(History { days: None }))?;
        w.create_collection("items", vec![field("text", "string")])?;
        let item = object(json!({ "text": "x".repeat(500) }));
        (0..100).try_for_each(|_| w.insert_json("items", &item).map(drop))
    })
    .unwrap();
    let mut bytes = {
        let mut state = journal.0.lock().unwrap();
        state.1.clear();
        state.0.clone()
    };
    let fill = object(json!({ "a": 7 }));
    db.change_alone(|w| w.add_fields("items", vec![field("a", "int").indexed()], &fill)).unwrap();
    let writes = std::mem::take(&mut journal.0.lock().unwrap().1);
    assert!(writes.len() > 1);

    let test = TestDb::new("add-crash");
    let mut found = Vec::new();
    for step in 0..=writes.len() {
        if step > 0 {
            let (offset, buf) = &writes[step - 1];
            put(&mut bytes, buf, *offset);
        }
        let path = test.path(&format!("{step}.lobster"));
        fs::write(&path, &bytes).unwrap();
        let db = Database::open(&path).unwrap();
        db.check().unwrap();
        let is_new = db.read().unwrap().catalog().collection("items").unwrap().fields.len() == 2;
        if is_new {
            let rows = db.query("items | where a = 7", &QueryOptions::default()).unwrap().rows;
            assert_eq!(rows.len(), 100);
        }
        found.push(is_new);
        drop(db);
        fs::remove_file(&path).unwrap();
    }
    assert_eq!((found[0], found[found.len() - 1]), (false, true));
    assert!(found.is_sorted(), "{found:?}");
}
