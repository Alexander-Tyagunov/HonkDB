//! Files in records: their content, their uses, and what happens to them in the history.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use honk_core::{Database, Error, Field, File, History, MAX_FILE, Result, State, Type, Value};
use honk_store::{Direction, Store, WriteTxn};
use serde_json::{Value as Json, json};

const FEATURE: &[u8] = b"files";

fn bills(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let fields = vec![Field::new("name", Type::String), Field::new("scan", Type::File)];
    test.db.change(move |writer| writer.create_collection("bills", fields.clone())).unwrap();
    test
}

fn keep_history(test: &TestDb) {
    test.db.change(|writer| writer.set_history(Some(History { days: Some(90) }))).unwrap();
}

fn file(name: &str, content: &[u8]) -> Value<'static> {
    Value::File(Box::new(File::new(name, None, content).unwrap()))
}

fn add(db: &Database, scan: Value<'static>) -> u64 {
    db.change(move |w| w.insert("bills", None, &[Value::Null, scan.clone()])).unwrap()
}

fn set(db: &Database, id: u64, scan: Value<'static>) {
    db.change(move |w| w.update("bills", id, &[(1, scan.clone())])).unwrap();
}

fn content(db: &Database, id: u64) -> Result<Vec<u8>> {
    let snapshot = db.read()?;
    snapshot.content(&snapshot.file("bills", id, "scan")?)
}

/// The number of contents in the file. It also makes sure that all numbers are right.
fn contents(test: &TestDb) -> u64 {
    test.db.check().unwrap();
    let copy = test.path("copy.honk");
    test.db.backup(&copy).unwrap();
    let count = Store::open(&copy).unwrap().read().unwrap().tree("files").unwrap().len();
    std::fs::remove_file(&copy).unwrap();
    count
}

#[test]
fn a_query_shows_the_name_and_never_the_content() {
    let test = bills("files-query");
    let big: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    let id = add(&test.db, file("Rechnung \"März\".pdf", &big));
    // Another program calculated the hash.
    assert_eq!(
        test.rows("bills | select scan"),
        concat!(
            r#"[[{"name":"Rechnung \"März\".pdf","type":"application/pdf","size":3000000,"#,
            r#""sha256":"4d3870d4655ed773027a713ea136507d22e076248e0e9cc920a996039653b76f"}]]"#
        )
    );
    assert_eq!(content(&test.db, id).unwrap(), big);
    let empty = add(&test.db, file("empty.txt", b""));
    assert_eq!(content(&test.db, empty).unwrap(), b"");
    let none = add(&test.db, Value::Null);
    assert!(content(&test.db, none).unwrap_err().to_string().contains("bills 3 has no scan"));
    assert_eq!(test.rows("bills | where scan = null | select id"), "[[3]]");
    assert!(content(&test.db, 99).unwrap_err().to_string().contains("no record 99"));
    let error = test.db.read().unwrap().file("bills", id, "name").unwrap_err();
    assert!(error.to_string().contains("is a string"), "{error}");
    for wrong in [
        "bills | sort scan",
        "bills | where scan = \"a\"",
        "bills | group scan | agg n = count()",
        "bills | agg n = max(scan)",
        "bills | select n = scan + 1",
    ] {
        assert!(test.error(wrong).contains("file"), "{wrong}: {}", test.error(wrong));
    }
}

#[test]
fn the_same_content_is_in_the_file_one_time() {
    let test = bills("files-same");
    let db = &test.db;
    let first = add(db, file("a.pdf", b"one"));
    let second = add(db, file("b.pdf", b"one"));
    assert_eq!(contents(&test), 1);
    set(db, first, file("c.pdf", b"two"));
    assert_eq!(contents(&test), 2);
    assert_eq!(content(db, second).unwrap(), b"one");
    // A change of another field keeps the file.
    db.change(move |w| w.update("bills", first, &[(0, Value::Str("x".into()))])).unwrap();
    assert_eq!(content(db, first).unwrap(), b"two");
    db.change(move |w| w.delete("bills", second)).unwrap();
    assert_eq!(contents(&test), 1);
    set(db, first, Value::Null);
    assert_eq!(contents(&test), 0);
    // The last use can move to another record in one change.
    let third = add(db, file("d.pdf", b"three"));
    let fourth = db.change(move |w| {
        w.delete("bills", third)?;
        w.insert("bills", None, &[Value::Null, file("e.pdf", b"three")])
    });
    assert_eq!(content(db, fourth.unwrap()).unwrap(), b"three");
    assert_eq!(contents(&test), 1);
}

#[test]
fn the_history_keeps_an_earlier_file_until_it_goes_away() {
    let test = bills("files-history");
    keep_history(&test);
    let db = &test.db;
    let id = add(db, file("a.pdf", b"one"));
    set(db, id, file("b.pdf", b"two"));
    assert_eq!(contents(&test), 2);
    let last = |db: &Database| db.read().unwrap().changes(None, 1).unwrap()[0].number;
    let number = last(db);
    db.change(move |w| w.undo(number)).unwrap();
    assert_eq!(content(db, id).unwrap(), b"one");
    assert_eq!(contents(&test), 2);
    db.change(move |w| w.delete("bills", id)).unwrap();
    let number = last(db);
    db.change(move |w| w.undo(number)).unwrap();
    assert_eq!(content(db, id).unwrap(), b"one");
    // A purge must leave no content of the record, and no hash.
    let other = add(db, file("other.pdf", b"two"));
    let has_hash = |id: u64, content: &[u8]| {
        let hash = File::new("a", None, content).unwrap().sha256_text();
        let states = db.read().unwrap().record_history("bills", id, 100).unwrap();
        states.iter().flat_map(|change| [&change.before, &change.after]).any(|state| {
            let State::Record(fields) = state else { return false };
            fields
                .iter()
                .any(|(_, value)| matches!(value, Value::File(file) if file.sha256_text() == hash))
        })
    };
    assert!(has_hash(id, b"one") && has_hash(id, b"two") && has_hash(other, b"two"));
    db.change(move |w| w.purge("bills", id)).unwrap();
    assert!(!has_hash(id, b"one") && !has_hash(id, b"two") && has_hash(other, b"two"));
    assert_eq!(contents(&test), 1);
    assert_eq!(content(db, other).unwrap(), b"two");
    db.change(move |w| w.delete("bills", other)).unwrap();
    assert_eq!(contents(&test), 1);
    db.change(|w| w.set_history(None)).unwrap();
    assert_eq!(contents(&test), 0);
}

#[test]
fn a_change_that_fails_leaves_no_content() {
    let test = bills("files-fail");
    let failed = test.db.change(|w| {
        w.insert("bills", None, &[Value::Null, file("a.pdf", b"one")])?;
        w.update("bills", 99, &[(0, Value::Null)])
    });
    assert!(failed.is_err());
    assert_eq!(contents(&test), 0);
    test.db.dry_run(|_, w| w.insert("bills", None, &[Value::Null, file("a.pdf", b"one")])).unwrap();
    assert_eq!(contents(&test), 0);
    // A file from another database has no content here.
    let other = bills("files-fail-other");
    let id = add(&other.db, file("a.pdf", b"one"));
    let stranger = other.db.read().unwrap().file("bills", id, "scan").unwrap();
    let value = Value::File(Box::new(stranger));
    let error = test.db.change(move |w| w.insert("bills", None, &[Value::Null, value.clone()]));
    assert!(error.unwrap_err().to_string().contains("does not have the content of 'a.pdf'"));
    assert_eq!(contents(&test), 0);
}

#[test]
fn json_gives_a_file_and_errors_do_not_repeat_the_content() {
    let test = bills("files-json");
    let insert = |scan: Json| {
        let record = json!({ "scan": scan });
        test.db.change(move |w| w.insert_json("bills", record.as_object().unwrap()))
    };
    let id = insert(json!({ "name": "a.bin", "content": "+/8=" })).unwrap();
    assert_eq!(content(&test.db, id).unwrap(), [0xFB, 0xFF]);
    let id = insert(json!({ "name": "note", "type": "text/plain", "text": "Größe" })).unwrap();
    assert_eq!(content(&test.db, id).unwrap(), "Größe".as_bytes());
    let secret = "c2VjcmV0!";
    for wrong in [
        json!(secret),
        json!([secret]),
        json!({ "name": "a", "content": secret }),
        json!({ "content": secret }),
        json!({ "name": "a", "content": secret, "text": secret }),
        json!({ "name": "../a", "text": secret }),
        json!({ "name": "a", "type": "x\r\ny", "text": secret }),
        // This is what a query returns. It has no content, so it cannot be a new file.
        json!({ "name": "a", "type": "text/plain", "size": 3, "sha256": "0".repeat(64) }),
        json!({ "name": "a", "text": secret, "sha256": "0".repeat(64) }),
    ] {
        let Error::Input(error) = insert(wrong.clone()).unwrap_err() else { panic!("{wrong}") };
        let text = format!("{error}{:?}", error.hint);
        assert!(!text.contains(secret) && error.hint.is_some(), "{wrong}: {text}");
    }
}

#[test]
fn the_limits_and_the_rules_hold() {
    assert!(File::new("a", None, vec![0; MAX_FILE]).is_ok());
    let error = File::new("a", None, vec![0; MAX_FILE + 1]).unwrap_err();
    assert!(error.to_string().contains("the most is 25 MB"), "{error}");
    let test = TestDb::new("files-rules");
    let create = |field: Field| {
        test.db.change(move |w| w.create_collection("a", vec![field.clone()])).unwrap_err()
    };
    let error = create(Field::new("f", Type::File).indexed()).to_string();
    assert!(error.contains("file field 'f' cannot have an index"), "{error}");
    let error = create(Field::new("f", Type::File).default_expression("null")).to_string();
    assert!(error.contains("cannot have a default"), "{error}");
}

#[test]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
fn only_a_database_with_a_file_field_needs_the_new_version() {
    let head = |test: &TestDb| std::fs::read(test.path("test.honk")).unwrap()[..8192].to_vec();
    let has = |bytes: &[u8]| bytes.windows(FEATURE.len()).any(|part| part == FEATURE);
    let test = TestDb::new("files-feature");
    test.db.change(|w| w.create_collection("a", vec![Field::new("n", Type::Int)])).unwrap();
    assert!(!has(&head(&test)));
    assert!(has(&head(&bills("files-feature-2"))));
}

#[test]
fn a_backup_and_an_upgrade_keep_the_files() {
    let test = bills("files-copy");
    keep_history(&test);
    let id = add(&test.db, file("a.pdf", &[7; 100_000]));
    set(&test.db, id, file("b.pdf", b"two"));
    let copy = test.path("moved.honk");
    test.db.backup(&copy).unwrap();
    Database::upgrade(&copy).unwrap();
    let db = Database::open(&copy).unwrap();
    db.check().unwrap();
    assert_eq!(content(&db, id).unwrap(), b"two");
    db.change(|w| w.undo(3)).unwrap();
    assert_eq!(content(&db, id).unwrap(), [7; 100_000]);
}

/// An error at the commit would also fail the changes of other callers.
#[test]
fn a_wrong_number_of_uses_fails_only_its_own_change() {
    let test = bills("files-uses");
    let id = add(&test.db, file("a.pdf", b"one"));
    let path = test.path("wrong.honk");
    test.db.backup(&path).unwrap();
    let hash = test.db.read().unwrap().file("bills", id, "scan").unwrap().sha256();
    let store = Store::open(&path).unwrap();
    let mut txn = store.write().unwrap();
    txn.put("file_uses", &hash, &[0u64.to_le_bytes(), 3u64.to_le_bytes()].concat()).unwrap();
    txn.commit().unwrap();
    drop(store);
    let db = Database::open(&path).unwrap();
    // A dry run ends the change and never commits.
    let error = db.dry_run(|_, w| w.delete("bills", id)).unwrap_err();
    assert!(error.to_string().contains("number of uses"), "{error}");
    add(&db, Value::Null);
}

#[test]
fn damage_in_a_file_is_reported() {
    type Damage = fn(&mut WriteTxn<'_>, &[u8]);
    let test = bills("files-damage");
    add(&test.db, file("a.pdf", b"one"));
    let cases: [(&str, Damage); 6] = [
        ("the content of a file is wrong", |t, hash| assert!(t.put("files", hash, b"two").is_ok())),
        ("a file has a wrong size", |t, hash| {
            assert!(t.put("files", hash, b"one!").is_ok());
        }),
        ("no record uses", |t, hash| assert!(t.delete("files", hash).is_ok())),
        ("no record uses", |t, _| assert!(t.put("files", &[1; 32], b"x").is_ok())),
        ("number of uses", |t, hash| {
            let uses = [2u64.to_le_bytes(), 3u64.to_le_bytes()].concat();
            t.put("file_uses", hash, &uses).unwrap();
        }),
        ("the use of a file is not valid", |t, hash| {
            assert!(t.put("file_uses", hash, &[1]).is_ok());
        }),
    ];
    for (n, (message, damage)) in cases.into_iter().enumerate() {
        let path = test.path(&format!("{n}.honk"));
        test.db.backup(&path).unwrap();
        let store = Store::open(&path).unwrap();
        let hash = {
            let snapshot = store.read().unwrap();
            let tree = snapshot.tree("files").unwrap();
            let mut range = tree.range(&[], None, Direction::Forward).unwrap();
            range.next_entry().unwrap().unwrap().key().to_vec()
        };
        let mut txn = store.write().unwrap();
        damage(&mut txn, &hash);
        txn.commit().unwrap();
        drop(store);
        let error = Database::open(&path).unwrap().check().unwrap_err().to_string();
        assert!(error.contains(message), "{n} {message}: {error}");
    }
}
