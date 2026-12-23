//! Readers and a writer at the same time.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use common::{Rng, TempDb};
use lobster_store::{Direction, ReadTxn, Store};

const ACCOUNTS: u64 = 500;
const TOTAL: u64 = ACCOUNTS * 1000;

fn total(snapshot: &ReadTxn) -> u64 {
    let tree = snapshot.tree("accounts").unwrap();
    let mut range = tree.range(&[], None, Direction::Forward).unwrap();
    let mut sum = 0;
    while let Some(entry) = range.next_entry().unwrap() {
        sum += u64::from_le_bytes(entry.value().unwrap()[..8].try_into().unwrap());
    }
    sum
}

/// Each commit moves money between accounts. A reader that sees a reused page or
/// half of a commit finds a wrong total. The small cache forces reads from the file.
#[test]
fn snapshots_stay_consistent_while_pages_are_reused() {
    let db = TempDb::new("bank");
    drop(Store::create(db.path()).unwrap());
    let store = Store::open_with_cache(db.path(), 32).unwrap();
    let mut txn = store.write().unwrap();
    for id in 0..ACCOUNTS {
        // The padding spreads the accounts over many pages.
        let mut value = 1000u64.to_le_bytes().to_vec();
        value.resize(200, 0);
        txn.put("accounts", &id.to_be_bytes(), &value).unwrap();
    }
    txn.commit().unwrap();

    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        for seed in 1..=6 {
            let (store, done) = (store.clone(), &done);
            scope.spawn(move || {
                let mut rng = Rng(seed);
                while !done.load(Ordering::Relaxed) {
                    let snapshot = store.read().unwrap();
                    assert_eq!(total(&snapshot), TOTAL);
                    // Some readers keep an old snapshot while commits continue.
                    if rng.below(4) == 0 {
                        thread::sleep(std::time::Duration::from_millis(rng.below(30)));
                        assert_eq!(total(&snapshot), TOTAL);
                    }
                }
            });
        }
        // A check reads one commit while the writer continues.
        let (checked, is_done) = (store.clone(), &done);
        scope.spawn(move || {
            while !is_done.load(Ordering::Relaxed) {
                checked.check().unwrap();
            }
        });
        let mut rng = Rng(99);
        for _ in 0..200 {
            let mut txn = store.write().unwrap();
            for _ in 0..20 {
                let (from, to) = (rng.below(ACCOUNTS), rng.below(ACCOUNTS));
                for (id, delta) in [(from, -1i64), (to, 1)] {
                    let key = id.to_be_bytes();
                    let old = txn.tree("accounts").unwrap().get(&key).unwrap().unwrap();
                    let mut value = old.to_vec();
                    let balance = u64::from_le_bytes(value[..8].try_into().unwrap());
                    value[..8].copy_from_slice(&(balance.wrapping_add_signed(delta)).to_le_bytes());
                    txn.put("accounts", &key, &value).unwrap();
                }
            }
            txn.commit().unwrap();
        }
        done.store(true, Ordering::Relaxed);
    });
    // How many pages are free now depends on how long the readers held their snapshots.
    // Without readers, commits must reuse these pages, so that the file stops growing.
    let count = |store: &Store| {
        let report = store.check().unwrap();
        report.live + report.free
    };
    let before = count(&store);
    for i in 0..200u64 {
        let mut txn = store.write().unwrap();
        for id in 0..ACCOUNTS / 10 {
            let key = (id * 10).to_be_bytes();
            let value = txn.tree("accounts").unwrap().get(&key).unwrap().unwrap().to_vec();
            txn.put("accounts", &key, &value).unwrap();
        }
        txn.put("rounds", b"last", &i.to_le_bytes()).unwrap();
        txn.commit().unwrap();
    }
    let after = count(&store);
    // 200 commits write thousands of pages.
    assert!(after < before + 200, "from {before} to {after} pages");
}
