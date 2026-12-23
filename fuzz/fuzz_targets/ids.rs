//! Adds and removes ranges of ids in a tree of the compact layout, and compares it with a set.
#![no_main]

use std::collections::BTreeSet;

use libfuzzer_sys::fuzz_target;
use lobster_store::{Direction, Feature, Store};

#[path = "../memory.rs"]
mod memory;

/// The number of steps that make one change of the tree.
const BATCH: usize = 6;

fn key(value: u8, id: u64) -> Vec<u8> {
    // Short, long and very long values. The zero at the end makes no value the start of another.
    let len = [0, 1, 3, 60, 300, 990][usize::from(value % 6)];
    let mut key = vec![1 + value % 6; len + 1];
    key[len] = 0;
    key.extend_from_slice(&id.to_be_bytes());
    key
}

fuzz_target!(|bytes: &[u8]| {
    let store = Store::create_in(Box::new(memory::Memory::default()), 64).unwrap();
    let mut txn = store.write().unwrap();
    txn.use_feature(Feature::CompactIndexes).unwrap();
    let mut model = BTreeSet::new();
    let mut changes = Vec::new();
    let steps = bytes.as_chunks::<6>().0;
    for (n, [action, value, a, b, count, step]) in steps.iter().take(150).enumerate() {
        // Ids near each other, far from each other, and at the end of the range.
        let start = u64::from(u16::from_le_bytes([*a, *b]));
        let start = match action >> 6 {
            0 | 1 => start,
            2 => start << 47,
            _ => u64::MAX - start,
        };
        let add = action & 1 == 0;
        // Many ids only sometimes, and few with a long value, so a run stays short.
        let count = if action & 6 == 6 { u64::from(*count) * 4 } else { u64::from(*count) / 8 };
        for i in 0..if value % 6 > 3 { count / 16 } else { count } {
            let Some(id) = start.checked_add(i << (step % 40)) else { break };
            let key = key(*value, id);
            if add {
                model.insert(key.clone());
            } else {
                model.remove(&key);
            }
            changes.push((key, add));
        }
        if n % BATCH == BATCH - 1 {
            txn.change_ids("t", &mut changes).unwrap();
            changes.clear();
        }
        if action & 0x3F == 0x3E {
            txn.commit().unwrap();
            txn = store.write().unwrap();
        }
    }
    txn.change_ids("t", &mut changes).unwrap();
    txn.commit().unwrap();

    store.check().unwrap();
    let read = store.read().unwrap();
    let tree = read.tree("t").unwrap();
    assert_eq!(tree.len(), model.len() as u64);
    let mut range = tree.range(&[], None, Direction::Forward).unwrap();
    for key in &model {
        assert_eq!(range.next_entry().unwrap().unwrap().key(), key.as_slice());
    }
    assert!(range.next_entry().unwrap().is_none());
    for (n, key) in model.iter().enumerate().step_by(1 + model.len() / 40) {
        assert_eq!(tree.key_at(n as u64).unwrap().as_ref(), Some(key));
        assert_eq!(tree.count(&[], Some(key)).unwrap(), n as u64);
        let mut back = tree.range(&[], Some(key), Direction::Reverse).unwrap();
        let before = model.range::<Vec<u8>, _>(..key).next_back();
        let entry = back.next_entry().unwrap();
        assert_eq!(entry.map(|entry| entry.key().to_vec()).as_ref(), before);
    }
});
