//! Damages a database behind the back of the database layer. Each kind of damage must be reported.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_core::{Database, Field, Type, Value};
use lobster_store::{Store, WriteTxn};

type Damage = fn(&mut WriteTxn<'_>);

fn key(id: u64) -> [u8; 8] {
    id.to_be_bytes()
}

#[test]
fn damage_in_records_indexes_and_links_is_reported() {
    let dir = std::env::temp_dir().join(format!("lobster-core-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("good.lobster");
    let db = Database::create(&path).unwrap();
    let mut w = db.write().unwrap();
    w.create_collection("customers", vec![Field::new("name", Type::String).indexed()]).unwrap();
    let link = Field::new("customer", Type::Link("customers".into()));
    w.create_collection("orders", vec![link, Field::new("total", Type::Int)]).unwrap();
    for n in 1..=500 {
        w.insert("customers", None, &[Value::Str(format!("customer {n}").into())]).unwrap();
        w.insert("orders", None, &[Value::Int(n), Value::Int(n * 10)]).unwrap();
    }
    w.commit().unwrap();
    let report = db.check().unwrap();
    assert_eq!((report.records, report.index_entries), (1000, 1000));
    drop(db);

    // Tag 3 is an int, and 20 is the stored form of 10.
    let cases: [(&str, Damage); 7] = [
        ("orders 7: a value", |t| {
            t.put("records/1", &key(7), &[3, 14, 99]).unwrap();
        }),
        ("is not a valid int", |t| {
            t.put("records/1", &key(7), &[3, 14, 1]).unwrap();
        }),
        ("more values than fields", |t| {
            t.put("records/1", &key(7), &[3, 14, 3, 20, 0]).unwrap();
        }),
        ("the index of 'customer' does not have it", |t| {
            t.put("records/1", &key(7), &[3, 16, 3, 20]).unwrap();
        }),
        ("the index of customers.name has a wrong size", |t| {
            t.change_ids("index/0/0", &mut [(b"other key".to_vec(), true)]).unwrap();
        }),
        ("above the next free id", |t| {
            t.put("schema", b"next_id/1", &400u64.to_le_bytes()).unwrap();
        }),
        ("links to 9, which does not exist", |t| {
            t.delete("records/0", &key(9)).unwrap();
            let entry = [&[1][..], b"customer 9", &[0, 0], &key(9)].concat();
            assert!(t.tree("index/0/0").unwrap().get(&entry).unwrap().is_some());
            t.change_ids("index/0/0", &mut [(entry, false)]).unwrap();
        }),
    ];
    for (n, (message, damage)) in cases.into_iter().enumerate() {
        let copy = dir.join(format!("{n}.lobster"));
        std::fs::copy(&path, &copy).unwrap();
        let store = Store::open(&copy).unwrap();
        let mut txn = store.write().unwrap();
        damage(&mut txn);
        txn.commit().unwrap();
        // The pages and the trees are correct, so only the database layer can find it.
        store.check().unwrap();
        drop(store);
        let error = Database::open(&copy).unwrap().check().unwrap_err().to_string();
        assert!(error.contains(message) || n == 0, "{message}: {error}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
