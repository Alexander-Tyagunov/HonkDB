//! Compares a tree of the compact layout with a `BTreeSet`.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::collections::BTreeSet;

use common::{Rng, TempDb, make_version_1};
use lobster_store::{Direction, Feature, MAX_KEY_LEN, Store, Tree};

type Model = BTreeSet<Vec<u8>>;

/// No value is the start of another one, because only the last byte is zero.
fn value(n: u64) -> Vec<u8> {
    let len = match n {
        0 => 0,
        1..30 => 1 + n as usize % 9,
        // The longest value makes the smallest blocks.
        30 => MAX_KEY_LEN - 9,
        _ => 200 + n as usize * 17 % 700,
    };
    let mut value = vec![1 + n as u8; len];
    value.push(0);
    value
}

fn random_id(rng: &mut Rng) -> u64 {
    match rng.below(40) {
        0 => u64::MAX - rng.below(3),
        1 => rng.next(),
        2 => rng.below(4),
        _ => rng.below(60_000),
    }
}

fn random_key(rng: &mut Rng) -> Vec<u8> {
    // Half of the keys have one of three values, so these have many blocks.
    let n = if rng.below(2) == 0 { rng.below(3) } else { rng.below(45) };
    [value(n), random_id(rng).to_be_bytes().to_vec()].concat()
}

/// A limit can be a key, a value, or something between or inside them.
fn random_limit(rng: &mut Rng) -> Vec<u8> {
    let mut limit = random_key(rng);
    match rng.below(4) {
        0 => limit.truncate(limit.len() - 8),
        1 => limit.truncate(rng.below(limit.len() as u64) as usize),
        2 => limit.push(rng.below(3) as u8),
        _ => {}
    }
    limit
}

fn assert_range(tree: &Tree<'_>, model: &Model, start: &[u8], end: Option<&[u8]>) {
    let in_range = |k: &&Vec<u8>| k.as_slice() >= start && end.is_none_or(|end| k.as_slice() < end);
    let mut expected: Vec<_> = model.iter().filter(in_range).collect();
    assert_eq!(tree.count(start, end).unwrap(), expected.len() as u64);
    assert_eq!(tree.has_key_in(start, end).unwrap(), !expected.is_empty());
    for direction in [Direction::Forward, Direction::Reverse] {
        let mut range = tree.range(start, end, direction).unwrap();
        for key in &expected {
            let entry = range.next_entry().unwrap().expect("the store has fewer keys");
            assert_eq!(entry.key(), key.as_slice());
            assert!(entry.value().unwrap().is_empty());
        }
        assert!(range.next_entry().unwrap().is_none());
        expected.reverse();
    }
}

fn assert_same(tree: &Tree<'_>, model: &Model, rng: &mut Rng) {
    assert_eq!(tree.len(), model.len() as u64);
    assert_range(tree, model, &[], None);
    for _ in 0..12 {
        let (a, b) = (random_limit(rng), random_limit(rng));
        assert_range(tree, model, &a.clone().min(b.clone()), Some(&a.clone().max(b)));
        assert_range(tree, model, &a, None);
        // The limits in the wrong order give nothing.
        assert_eq!(tree.count(b"\xFF", Some(&a)).unwrap(), 0);
        let key = random_key(rng);
        assert_eq!(tree.get(&key).unwrap().is_some(), model.contains(&key));
        let n = rng.below(model.len() as u64 + 2);
        assert_eq!(tree.key_at(n).unwrap().as_ref(), model.iter().nth(n as usize));
        if let Some(key) = model.iter().nth(n as usize) {
            assert!(tree.get(key).unwrap().is_some());
        }
    }
}

fn run(seed: u64, version: u32) {
    let db = TempDb::new(&format!("compact-{seed}-{version}"));
    let mut rng = Rng(seed);
    let mut model = Model::new();
    drop(Store::create(db.path()).unwrap());
    if version == 1 {
        make_version_1(&db.path());
    }
    for round in 0..14 {
        let store = Store::open_with_cache(db.path(), 64).unwrap();
        for _ in 0..4 {
            let mut next = model.clone();
            let mut txn = store.write().unwrap();
            assert_eq!(txn.use_feature(Feature::CompactIndexes).is_ok(), version == 2);
            // One change, a few, or many in one call. Later rounds remove almost all keys.
            for _ in 0..rng.below(12) {
                let size = [1, 8, 2500][rng.below(3) as usize];
                let mut changes = Vec::new();
                for _ in 0..=rng.below(size) {
                    let add = rng.below(100) < if round < 7 { 80 } else { 15 };
                    let near = next.range(random_key(&mut rng)..).next().cloned();
                    let key = near.filter(|_| !add).unwrap_or_else(|| random_key(&mut rng));
                    if add {
                        next.insert(key.clone());
                    } else {
                        next.remove(&key);
                    }
                    changes.push((key, add));
                }
                if round == 13 {
                    changes.extend(next.iter().map(|key| (key.clone(), false)));
                    next.clear();
                }
                txn.change_ids("t", &mut changes).unwrap();
            }
            assert_same(&txn.tree("t").unwrap(), &next, &mut rng);
            if rng.below(4) > 0 {
                txn.commit().unwrap();
                model = next;
            }
        }
        store.check().unwrap();
        assert_same(&store.read().unwrap().tree("t").unwrap(), &model, &mut rng);
    }
}

#[test]
fn matches_a_btree_set() {
    let seeds: u64 = if cfg!(debug_assertions) { 3 } else { 40 };
    (1..=seeds).for_each(|seed| run(seed * 0x9E37_79B9, 2));
}

/// Without the feature, the same calls make a tree with one cell for each key.
#[test]
fn matches_a_btree_set_in_a_version_1_file() {
    run(0x01D_F11E, 1);
}

#[test]
fn ids_need_little_space() {
    let size = |compact: bool| {
        let db = TempDb::new(&format!("compact-size-{compact}"));
        let store = Store::create(db.path()).unwrap();
        let mut txn = store.write().unwrap();
        if compact {
            txn.use_feature(Feature::CompactIndexes).unwrap();
        }
        let key = |id: u64| [&[1, id as u8 % 4, 0][..], &id.to_be_bytes()].concat();
        let mut changes: Vec<_> = (0..100_000).map(|id| (key(id), true)).collect();
        txn.change_ids("t", &mut changes).unwrap();
        txn.commit().unwrap();
        store.check().unwrap().live
    };
    let (compact, counted) = (size(true), size(false));
    assert!(compact * 10 < counted, "{compact} pages, and {counted} without lists");
}

#[test]
fn a_tree_of_ids_has_no_values() {
    let db = TempDb::new("compact-put");
    let store = Store::create(db.path()).unwrap();
    let mut txn = store.write().unwrap();
    txn.use_feature(Feature::CompactIndexes).unwrap();
    assert!(txn.change_ids("t", &mut [(b"short".to_vec(), true)]).is_err());
    txn.change_ids("t", &mut [(b"a long key".to_vec(), true)]).unwrap();
    assert!(txn.put("t", b"key", b"value").is_err());
    assert!(txn.delete("t", b"a long key").is_err());
    // These errors come before a change, so the transaction can continue.
    txn.commit().unwrap();
    assert_eq!(store.read().unwrap().tree("t").unwrap().len(), 1);
}
