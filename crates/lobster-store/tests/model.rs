//! Runs random operations on the store and on a `BTreeMap`, and compares them.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::collections::BTreeMap;

use common::{Rng, TempDb, make_version_1};
use lobster_store::{Direction, MAX_KEY_LEN, Store, Tree};

type Model = BTreeMap<Vec<u8>, Vec<u8>>;

fn random_key(rng: &mut Rng) -> Vec<u8> {
    let id = rng.below(3000);
    let mut key = format!("k{id}").into_bytes();
    // Long keys make branch pages split and merge.
    if id.is_multiple_of(5) {
        key.resize(20 + (id as usize * 7) % (MAX_KEY_LEN - 19), b'x');
    }
    key
}

fn random_value(rng: &mut Rng) -> Vec<u8> {
    let len = match rng.below(20) {
        0 => rng.below(20_000),
        1..4 => rng.below(1_500),
        _ => rng.below(60),
    };
    vec![rng.next() as u8; len as usize]
}

fn assert_same(tree: &Tree<'_>, model: &Model, rng: &mut Rng) {
    assert_eq!(tree.len(), model.len() as u64);
    assert_range(tree, model, &[], None);
    for n in [0, rng.below(3000), tree.len().saturating_sub(1), tree.len()] {
        assert_eq!(tree.key_at(n).unwrap().as_ref(), model.keys().nth(n as usize));
    }
    for _ in 0..10 {
        let (a, b) = (random_key(rng), random_key(rng));
        assert_range(tree, model, &a.clone().min(b.clone()), Some(&a.max(b)));
        let key = random_key(rng);
        assert_eq!(tree.get(&key).unwrap().as_deref(), model.get(&key).map(Vec::as_slice));
    }
}

fn assert_range(tree: &Tree<'_>, model: &Model, start: &[u8], end: Option<&[u8]>) {
    let in_range = |k: &[u8]| k >= start && end.is_none_or(|end| k < end);
    let mut expected: Vec<_> = model.iter().filter(|(k, _)| in_range(k)).collect();
    assert_eq!(tree.count(start, end).unwrap(), expected.len() as u64);
    assert_eq!(tree.has_key_in(start, end).unwrap(), !expected.is_empty());
    for direction in [Direction::Forward, Direction::Reverse] {
        let mut range = tree.range(start, end, direction).unwrap();
        for (key, value) in &expected {
            let entry = range.next_entry().unwrap().expect("the store has fewer keys");
            assert_eq!(entry.key(), key.as_slice());
            assert_eq!(&*entry.value().unwrap(), value.as_slice());
        }
        assert!(range.next_entry().unwrap().is_none());
        expected.reverse();
    }
}

fn run(seed: u64, version: u32) {
    let db = TempDb::new(&format!("model-{seed}-{version}"));
    let mut rng = Rng(seed);
    let mut models = [Model::new(), Model::new()];
    drop(Store::create(db.path()).unwrap());
    if version == 1 {
        make_version_1(&db.path());
    }

    for round in 0..12 {
        // A small cache makes the test read pages back from the file.
        let store = Store::open_with_cache(db.path(), 64).unwrap();
        for _ in 0..4 {
            let mut next = models.clone();
            let mut txn = store.write().unwrap();
            // Later rounds delete more, so the trees shrink to almost nothing.
            let delete_percent = if round < 6 { 20 } else { 75 };
            for _ in 0..rng.below(1200) {
                let which = rng.below(2) as usize;
                let (name, model) = (["a", "b"][which], &mut next[which]);
                let key = random_key(&mut rng);
                if rng.below(100) < delete_percent {
                    let existed = model.remove(&key).is_some();
                    assert_eq!(txn.delete(name, &key).unwrap(), existed);
                } else {
                    let value = random_value(&mut rng);
                    let added = txn.put(name, &key, &value).unwrap();
                    assert_eq!(added, model.insert(key, value).is_none());
                }
            }
            assert_same(&txn.tree("a").unwrap(), &next[0], &mut rng);
            if rng.below(4) > 0 {
                txn.commit().unwrap();
                models = next;
            }
        }
        store.check().unwrap();
        assert_eq!(store.is_old_format(), version == 1);
        let snapshot = store.read().unwrap();
        for (name, model) in ["a", "b"].iter().zip(&models) {
            assert_same(&snapshot.tree(name).unwrap(), model, &mut rng);
        }
    }
}

#[test]
fn matches_a_btree_map_seed_1() {
    run(0x1057_E12D, 2);
}

#[test]
fn matches_a_btree_map_seed_2() {
    run(0xC1A7_5EED, 2);
}

#[test]
fn matches_a_btree_map_seed_3() {
    run(0x5EA_F00D, 2);
}

/// A file of format 1 has no counts, and its new pages must stay readable for old programs.
#[test]
fn matches_a_btree_map_in_a_version_1_file() {
    run(0x01D_F11E, 1);
}

#[test]
fn estimate_is_exact_with_counts() {
    let db = TempDb::new("estimate");
    let store = Store::create(db.path()).unwrap();
    let mut txn = store.write().unwrap();
    for i in 0..50_000u32 {
        txn.put("t", &i.to_be_bytes(), b"value").unwrap();
    }
    let tree = txn.tree("t").unwrap();
    let estimate = tree.estimate(&10_000u32.to_be_bytes(), Some(&20_000u32.to_be_bytes()));
    assert_eq!(estimate.unwrap(), 10_000);
}

#[test]
fn a_transaction_knows_its_memory() {
    let db = TempDb::new("memory");
    let store = Store::create(db.path()).unwrap();
    let mut txn = store.write().unwrap();
    assert_eq!(txn.memory(), 0);
    for i in 0..10_000u32 {
        txn.put("t", &i.to_be_bytes(), &[7; 100]).unwrap();
    }
    // The pages are at least half full, and there is a little more than the values.
    let memory = txn.memory();
    assert!((1_000_000..3_000_000).contains(&memory), "{memory}");
    txn.put("t", &[0; 4], &[8; 100]).unwrap();
    assert_eq!(txn.memory(), memory, "the page is in the memory already");
    txn.commit().unwrap();

    // A new transaction holds only what it changes.
    let mut txn = store.write().unwrap();
    assert_eq!(txn.memory(), 0);
    txn.put("t", &[0; 4], &[9; 100]).unwrap();
    assert!((1..100_000).contains(&txn.memory()), "{}", txn.memory());
}

/// The largest error for ranges of an index with values of different frequency. Keys come in the
/// order of the ids, as they do in a real index, so some parts of the tree are fuller than others.
#[test]
fn estimate_is_close_when_pages_are_not_equally_full() {
    let db = TempDb::new("estimate-uneven");
    drop(Store::create(db.path()).unwrap());
    // With counts, an estimate is exact. A tree of format 1 has only its pages to look at.
    make_version_1(&db.path());
    let store = Store::open(db.path()).unwrap();
    let mut rng = Rng(3);
    let mut counts = [0u64; 24];
    // Some values stop early or start late: their pages stay full, or half full.
    for batch in 0..30u64 {
        let mut txn = store.write().unwrap();
        for i in 0..10_000 {
            let value = match rng.below(100) {
                0..50 => 20,
                50..70 => 21 + batch / 10,
                _ => rng.below(20),
            };
            counts[value as usize] += 1;
            let key = [&[value as u8][..], &(batch * 10_000 + i).to_be_bytes()].concat();
            txn.put("t", &key, b"").unwrap();
        }
        txn.commit().unwrap();
    }
    let snapshot = store.read().unwrap();
    let tree = snapshot.tree("t").unwrap();
    let check = |start: u8, end: u8, exact: u64| {
        let estimate = tree.estimate(&[start], Some(&[end])).unwrap();
        let error = estimate as f64 / exact as f64;
        assert!((0.8..1.25).contains(&error), "{start}..{end}: {estimate} of {exact}");
    };
    for (value, count) in counts.iter().enumerate() {
        check(value as u8, value as u8 + 1, *count);
        check(0, value as u8 + 1, counts[..=value].iter().sum());
    }
    assert_eq!(tree.estimate(&[9], Some(&[9])).unwrap(), 0);
    assert_eq!(tree.estimate(&[9], Some(&[3])).unwrap(), 0);
}
