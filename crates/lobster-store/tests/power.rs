//! Cuts the power at each step, and makes each operation of the disk fail.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[allow(dead_code, reason = "this test needs no file")]
mod common;
#[path = "common/disk.rs"]
mod disk;

use std::collections::BTreeMap;

use common::Rng;
use disk::{Disk, Fault, Safety, Step, cut};
use lobster_store::{Direction, Feature, PAGE_SIZE, Store};

/// A small cache, so that most reads go to the disk.
const CACHE: usize = 16;

type Model = BTreeMap<Vec<u8>, Vec<u8>>;

/// `LOBSTER_MORE=50` runs 50 times as many cases.
fn more() -> u64 {
    std::env::var("LOBSTER_MORE").map_or(1, |n| n.parse().unwrap())
}

/// Makes random changes in one transaction. The model changes only when the commit succeeds.
fn commit(store: &Store, model: &mut Model, rng: &mut Rng) -> lobster_store::Result<Model> {
    let mut next = model.clone();
    let mut txn = store.write()?;
    let mut result = Ok(());
    for _ in 0..1 + rng.below(12) {
        let key = format!("key {:03}", rng.below(300)).into_bytes();
        // Some values need overflow pages.
        let len = if rng.below(8) == 0 { 6000 } else { rng.below(700) };
        let value = vec![rng.below(250) as u8; len as usize];
        result = result.and_then(|()| {
            if rng.below(3) == 0 {
                next.remove(&key);
                txn.delete("t", &key).map(|_| ())
            } else {
                next.insert(key.clone(), value.clone());
                txn.put("t", &key, &value).map(|_| ())
            }
        });
    }
    // Many ids of a few values, in a tree with lists of ids.
    let mut ids = Vec::new();
    for _ in 0..rng.below(3) * rng.below(150) {
        let value = [b"id a\0", b"id b\0", b"id c\0"][rng.below(3) as usize];
        let entry = [&value[..], &rng.below(2000).to_be_bytes()].concat();
        let add = rng.below(3) > 0;
        if add {
            next.insert(entry.clone(), Vec::new());
        } else {
            next.remove(&entry);
        }
        ids.push((entry, add));
    }
    result = result.and_then(|()| {
        txn.use_feature(Feature::CompactIndexes)?;
        txn.change_ids("ids", &mut ids)?;
        // Pages at the end of the file that the same commit drops.
        if rng.below(4) == 0 {
            txn.put("t", b"key dropped", &vec![1; 1 + rng.below(30_000) as usize])?;
            txn.delete("t", b"key dropped")?;
        }
        Ok(())
    });
    match result.and_then(|()| txn.commit()) {
        Ok(()) => {
            model.clone_from(&next);
            Ok(next)
        }
        // The caller must know what a commit with an unknown result wanted to write.
        Err(error) => {
            *model = next;
            Err(error)
        }
    }
}

fn content(store: &Store) -> lobster_store::Result<Model> {
    let snapshot = store.read()?;
    let mut model = Model::new();
    for name in ["t", "ids"] {
        let mut range = snapshot.tree(name)?.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            model.insert(entry.key().to_vec(), entry.value()?.to_vec());
        }
    }
    Ok(model)
}

/// Opens the bytes that survived. They must have one of the states, without any damage.
fn recover(disk: &Disk, allowed: &[&Model], what: &str) -> (Store, Model) {
    let store = Store::open_in(Box::new(disk.clone()), CACHE)
        .unwrap_or_else(|error| panic!("{what}: cannot open: {error}"));
    store.check().unwrap_or_else(|error| panic!("{what}: check: {error}"));
    let found = content(&store).unwrap_or_else(|error| panic!("{what}: read: {error}"));
    assert!(allowed.contains(&&found), "{what}: this is not the last or the previous commit");
    (store, found)
}

/// Repeats the steps, and gives the safe bytes and the writes that are not safe after each one.
fn each_step(mut safety: Safety, log: &[Step], mut visit: impl FnMut(usize, &[u8], &Pending)) {
    for (step, event) in log.iter().enumerate() {
        safety.step(event);
        if matches!(event, Step::SyncData) {
            assert!(safety.pending.is_empty(), "step {step}: a new place needs a complete sync");
        }
        visit(step, &safety.durable, &safety.pending);
    }
}

type Pending = Vec<(usize, Vec<u8>)>;

#[test]
fn a_power_cut_at_each_step_keeps_the_last_or_the_previous_commit() {
    for seed in 1..=6 * more() {
        let mut rng = Rng(seed * 7919);
        let disk = Disk::new(Vec::new(), seed);
        let store = Store::create_in(Box::new(disk.clone()), CACHE).unwrap();
        // The state after each commit, and the number of steps when the commit returned.
        let mut states = vec![(disk.steps(), Model::new())];
        let mut model = Model::new();
        let mut reader = None;
        for i in 0..40 {
            // An old snapshot holds pages back, so the freelist has old and new batches.
            if i % 7 == 0 {
                reader = Some(store.read().unwrap());
            }
            commit(&store, &mut model, &mut rng).unwrap();
            // A transaction can delete only keys that do not exist. It then writes nothing.
            if disk.steps() > states[states.len() - 1].0 {
                states.push((disk.steps(), model.clone()));
            }
        }
        drop(reader);

        each_step(Safety::default(), &disk.log(), |step, durable, pending| {
            // Before this, the database was not created yet.
            if step + 1 < states[0].0 {
                return;
            }
            let last = states.partition_point(|(steps, _)| *steps <= step + 1) - 1;
            let next = (last + 1).min(states.len() - 1);
            // The disk loses the newest meta page while the next commit writes its data.
            let writes_meta = pending.iter().any(|(offset, _)| *offset < 2 * PAGE_SIZE);
            if last > 0 && !writes_meta {
                let mut bytes = cut(durable, pending, &mut rng);
                let txid = |slot: usize| bytes[slot * PAGE_SIZE + 8..][..8].try_into().unwrap();
                let newest = usize::from(u64::from_le_bytes(txid(1)) > u64::from_le_bytes(txid(0)));
                bytes[newest * PAGE_SIZE + 100] ^= 1;
                let disk = Disk::new(bytes, rng.next());
                let what = format!("seed {seed}, step {step}, lost meta page");
                recover(&disk, &[&states[last - 1].1], &what);
            }
            for round in 0..4 {
                let what = format!("seed {seed}, step {step}, round {round}");
                let disk = Disk::new(cut(durable, pending, &mut rng), rng.next());
                let allowed = [&states[last].1, &states[next].1];
                let (store, mut model) = recover(&disk, &allowed, &what);
                // The database must also survive a second cut after new commits.
                if step % 5 == 0 {
                    let mut before = model.clone();
                    for _ in 0..3 {
                        before.clone_from(&model);
                        commit(&store, &mut model, &mut rng).unwrap();
                    }
                    drop(store);
                    let disk = Disk::new(disk.cut(&mut rng), rng.next());
                    recover(&disk, &[&model], &format!("{what}, second cut"));
                }
            }
        });
    }
}

#[test]
fn a_failed_operation_never_loses_a_commit() {
    for fault in [Fault::Write, Fault::Sync, Fault::Read] {
        for count in 0..60 {
            for seed in 1..=4 * more() {
                fail_once(fault, count, seed);
            }
        }
    }
}

fn fail_once(fault: Fault, count: usize, seed: u64) {
    let what = format!("{fault:?} {count}, seed {seed}");
    let mut rng = Rng(seed * 104_729 + count as u64);
    let disk = Disk::new(Vec::new(), rng.next());
    let store = Store::create_in(Box::new(disk.clone()), CACHE).unwrap();
    let mut good = Model::new();
    for _ in 0..5 {
        commit(&store, &mut good, &mut rng).unwrap();
    }
    disk.fail(fault, count);
    let mut wanted = good.clone();
    for _ in 0..40 {
        wanted.clone_from(&good);
        if commit(&store, &mut wanted, &mut rng).is_err() {
            break;
        }
        good.clone_from(&wanted);
    }
    if disk.take_fault() {
        return;
    }
    // Readers continue on the last good commit. No writer can say that it succeeded after a
    // failed sync, because the data before it can be missing.
    assert_eq!(content(&store).unwrap(), good, "{what}: the reader");
    let mut acked = good.clone();
    let mut possible = vec![good.clone(), wanted];
    for _ in 0..3 {
        let mut next = acked.clone();
        if commit(&store, &mut next, &mut rng).is_ok() {
            assert_ne!(fault, Fault::Sync, "{what}: a commit succeeded after a failed sync");
            acked.clone_from(&next);
            possible = vec![next];
        }
    }
    drop(store);

    // The power fails at once, or the program starts again on the same system and continues.
    if seed.is_multiple_of(2) {
        let disk = Disk::new(disk.cut(&mut rng), rng.next());
        recover(&disk, &possible.iter().collect::<Vec<_>>(), &format!("{what}, cut"));
        return;
    }
    let allowed: Vec<&Model> = possible.iter().collect();
    let (store, mut model) = recover(&disk, &allowed, &format!("{what}, open again"));
    // A writer that starts can rely on what it sees, also when it then changes nothing.
    store.write().unwrap().commit().unwrap();
    let after = Disk::new(disk.cut(&mut rng), rng.next());
    recover(&after, &[&model], &format!("{what}, cut after an empty commit"));

    // Cut the power at each step of the next commits.
    let (start, first) = (disk.safety(), disk.steps());
    let mut states = vec![(0, model.clone())];
    for _ in 0..4 {
        commit(&store, &mut model, &mut rng).unwrap();
        states.push((disk.steps() - first, model.clone()));
    }
    each_step(start, &disk.log()[first..], |step, durable, pending| {
        let last = states.partition_point(|(steps, _)| *steps <= step + 1) - 1;
        let next = (last + 1).min(states.len() - 1);
        let allowed = [&states[last].1, &states[next].1];
        let disk = Disk::new(cut(durable, pending, &mut rng), rng.next());
        recover(&disk, &allowed, &format!("{what}, cut at {step} after open"));
    });
}

/// The power fails after a commit that made the file longer.
#[test]
fn a_longer_file_survives_a_power_cut_after_the_commit() {
    let disk = Disk::new(Vec::new(), 1);
    let mut store = Store::create_in(Box::new(disk.clone()), CACHE).unwrap();
    let mut model = Model::new();
    let (mut size, mut longer) = (0, 0);
    for round in 0..60u32 {
        let mut txn = store.write().unwrap();
        let (key, value) = (round.to_be_bytes().to_vec(), vec![round as u8; 9000]);
        txn.put("t", &key, &value).unwrap();
        model.insert(key, value);
        // The commit has new pages that it drops again.
        txn.put("t", b"dropped", &vec![1; 30_000]).unwrap();
        let (key, value) = (b"stays".to_vec(), vec![round as u8; 20_000]);
        txn.put("t", &key, &value).unwrap();
        model.insert(key, value);
        txn.delete("t", b"dropped").unwrap();
        txn.commit().unwrap();

        // Nothing survives that is not safe.
        let safe = disk.safety().durable;
        longer += u32::from(safe.len() > size);
        size = safe.len();
        let what = format!("round {round}");
        recover(&Disk::new(safe, 1), &[&model], &what);
        // A program that starts again does not know which places are safe.
        if round % 7 == 0 {
            drop(store);
            (store, _) = recover(&disk, &[&model], &what);
        }
    }
    assert!(longer > 20, "only {longer} commits made the file longer");
}

/// A complete sync writes more to the disk, so most commits must not need it.
#[test]
fn small_commits_soon_need_no_complete_sync() {
    let disk = Disk::new(Vec::new(), 1);
    let store = Store::create_in(Box::new(disk.clone()), CACHE).unwrap();
    let update = |n: u32| {
        let mut txn = store.write().unwrap();
        txn.put("t", b"key", &n.to_be_bytes()).unwrap();
        txn.commit().unwrap();
    };
    (0..20).for_each(update);
    let first = disk.steps();
    (0..50).for_each(update);
    let log = &disk.log()[first..];
    assert!(!log.iter().any(|step| matches!(step, Step::Sync)));
    assert_eq!(log.iter().filter(|step| matches!(step, Step::SyncData)).count(), 100);
}
