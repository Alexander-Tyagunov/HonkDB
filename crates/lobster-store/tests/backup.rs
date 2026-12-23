//! A copy of one commit while a writer works.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use common::TempDb;
use lobster_store::{Direction, Store};

const KEYS: u64 = 400;

/// Each commit writes its number to all keys, so a mixture of two commits is visible.
fn write(store: &Store, round: u64) {
    let mut txn = store.write().unwrap();
    for key in 0..KEYS {
        let mut value = round.to_le_bytes().to_vec();
        value.resize(if key == 0 { 20_000 } else { 100 }, round as u8);
        txn.put("rounds", &key.to_be_bytes(), &value).unwrap();
    }
    txn.commit().unwrap();
}

/// Returns the one round that all keys have.
fn round(store: &Store) -> u64 {
    let read = store.read().unwrap();
    let tree = read.tree("rounds").unwrap();
    let mut range = tree.range(&[], None, Direction::Forward).unwrap();
    let mut rounds = Vec::new();
    while let Some(entry) = range.next_entry().unwrap() {
        rounds.push(u64::from_le_bytes(entry.value().unwrap()[..8].try_into().unwrap()));
    }
    assert_eq!(rounds.len() as u64, KEYS);
    assert!(rounds.iter().all(|r| *r == rounds[0]), "two commits in one copy");
    rounds[0]
}

#[test]
fn a_backup_has_one_commit_while_a_writer_works() {
    let db = TempDb::new("backup-source");
    let store = Store::create(db.path()).unwrap();
    write(&store, 1);
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut next = 2;
            while !done.load(Ordering::Relaxed) {
                write(&store, next);
                next += 1;
            }
        });
        let mut last = 0;
        for i in 0..15 {
            let target = TempDb::new(&format!("backup-{i}"));
            let copy = store.backup(target.path()).unwrap();
            copy.check().unwrap();
            assert!(round(&copy) >= last);
            last = round(&copy);
            drop(copy);

            // The copy is a normal database after a new start.
            let copy = Store::open(target.path()).unwrap();
            assert!(!copy.is_recovered());
            for next in [1000, 1001, 1002] {
                write(&copy, next);
                assert_eq!(round(&copy), next);
            }
            copy.check().unwrap();
        }
        done.store(true, Ordering::Relaxed);
        assert!(last > 1, "the writer did not work during the copies");
    });
}

#[test]
fn a_backup_never_replaces_a_file_and_has_no_deleted_data() {
    let db = TempDb::new("backup-old");
    let store = Store::create(db.path()).unwrap();
    let mut txn = store.write().unwrap();
    txn.put("notes", b"a", &b"a secret note ".repeat(1000)).unwrap();
    txn.commit().unwrap();
    let mut txn = store.write().unwrap();
    txn.delete("notes", b"a").unwrap();
    txn.commit().unwrap();

    let target = TempDb::new("backup-new");
    std::fs::write(target.path(), "other data").unwrap();
    assert!(store.backup(target.path()).is_err());
    assert_eq!(std::fs::read(target.path()).unwrap(), b"other data");
    std::fs::remove_file(target.path()).unwrap();

    drop(store.backup(target.path()).unwrap());
    let has_note = |path| std::fs::read(path).unwrap().windows(13).any(|b| b == b"a secret note");
    drop(store);
    assert!(has_note(db.path()));
    assert!(!has_note(target.path()));
}
