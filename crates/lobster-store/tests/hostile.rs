//! Files that an attacker prepared. All checksums are correct and the content is wrong.
//!
//! Each operation must end with a result or an error: no panic, no endless loop, no huge
//! allocation. An error of the operating system is also correct, for a page that does not exist.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::path::Path;

use common::{Rng, TempDb, seal};
use lobster_store::{Direction, Feature, PAGE_SIZE, ReadTxn, Result, Store};

const FILES: u64 = if cfg!(debug_assertions) { 3000 } else { 30_000 };

fn key(n: u64) -> Vec<u8> {
    format!("key {n:06} {}", "k".repeat(n as usize % 90)).into_bytes()
}

/// A key of a tree with lists of ids. The values have very different numbers of ids and lengths.
fn id_key(n: u64) -> Vec<u8> {
    let value = if n.is_multiple_of(3) { 0 } else { n % 40 };
    let mut key = vec![b'a' + value as u8; 1 + value as usize * 11];
    key.push(0);
    key.extend_from_slice(&(n * n).to_be_bytes());
    key
}

/// Makes a file with branches, large values, lists of ids and free pages.
fn build(path: &Path) -> Vec<u8> {
    let store = Store::create(path).unwrap();
    for round in 0..3 {
        let mut txn = store.write().unwrap();
        txn.use_feature(Feature::CompactIndexes).unwrap();
        let mut ids: Vec<_> = (0..1500).map(|n| (id_key(n * 3 + round), true)).collect();
        ids.extend((0..200).map(|n| (id_key(n * 7 + round), false)));
        txn.change_ids("c", &mut ids).unwrap();
        for n in (round..900).step_by(3) {
            let len = if n % 100 == 0 { 9000 } else { n as usize % 200 };
            txn.put("a", &key(n), &vec![n as u8; len]).unwrap();
        }
        for n in (0..200).step_by(2 + round as usize) {
            txn.delete("a", &key(n)).unwrap();
            txn.put("b", &n.to_be_bytes(), b"x").unwrap();
        }
        txn.commit().unwrap();
    }
    store.check().unwrap();
    drop(store);
    std::fs::read(path).unwrap()
}

/// Changes some fields that the code depends on.
fn damage(file: &mut [u8], rng: &mut Rng) {
    let pages = (file.len() / PAGE_SIZE) as u64;
    for _ in 0..=rng.below(3) {
        let id = rng.below(pages) as usize;
        let page = id * PAGE_SIZE;
        match rng.below(7) {
            // The header: kind, count, transaction id, next page, heap start and garbage.
            0 => file[page + 4 + rng.below(20) as usize] = rng.next() as u8,
            // A slot, or a field of a meta page.
            1 => file[page + 24 + rng.below(60) as usize] = rng.next() as u8,
            2 => file[page + rng.below(PAGE_SIZE as u64) as usize] = rng.next() as u8,
            // A page id at a random place, for loops and shared pages.
            3 => {
                let at = page + 24 + rng.below(PAGE_SIZE as u64 - 32) as usize;
                file[at..at + 8].copy_from_slice(&rng.below(pages + 2).to_le_bytes());
            }
            // A child of a branch, or the first page of a large value, in its exact position.
            4 => {
                let slot = page + 24 + 2 * rng.below(8) as usize;
                let cell = usize::from(u16::from_le_bytes([file[slot], file[slot + 1]]));
                if (24..PAGE_SIZE - 10).contains(&cell) {
                    let at = page + cell + 2;
                    file[at..at + 8].copy_from_slice(&rng.below(pages).to_le_bytes());
                }
            }
            // The count of a child.
            5 => {
                let slot = page + 24 + 2 * rng.below(8) as usize;
                let cell = usize::from(u16::from_le_bytes([file[slot], file[slot + 1]]));
                if (24..PAGE_SIZE - 16).contains(&cell) {
                    let count = [rng.below(300), 0, u64::MAX][rng.below(3) as usize];
                    let at = page + cell + 10;
                    file[at..at + 6].copy_from_slice(&count.to_le_bytes()[..6]);
                }
            }
            _ => {
                let from = rng.below(pages) as usize * PAGE_SIZE;
                file.copy_within(from..from + PAGE_SIZE, page);
            }
        }
        seal(file, id);
    }
}

/// Uses each operation of the store.
fn use_file(path: &Path, rng: &mut Rng) -> Result<()> {
    let store = Store::open_with_cache(path, 64)?;
    let is_good = store.check().is_ok();
    let read = store.read()?;
    for name in ["a", "b", "c"] {
        for direction in [Direction::Forward, Direction::Reverse] {
            let _ = scan(&read, name, direction);
        }
        if is_good {
            assert_counts(&read, name, rng);
        }
        if let Ok(tree) = read.tree(name) {
            let _ = tree.get(&key(rng.below(900)));
            let _ = tree.estimate(&key(rng.below(900)), None);
            let _ = tree.count(&key(rng.below(900)), Some(&key(rng.below(900))));
            let _ = tree.key_at(rng.below(5000));
            let (start, end) = (id_key(rng.below(4500)), id_key(rng.below(4500)));
            let _ = tree.get(&start);
            let _ = tree.count(&start, Some(&end));
            let _ = tree.has_key_in(&start, Some(&end));
            for direction in [Direction::Forward, Direction::Reverse] {
                let _ = tree
                    .range(&start, Some(&end), direction)
                    .and_then(|mut r| r.next_entry().map(drop));
            }
        }
    }
    drop(read);
    for _ in 0..3 {
        let mut txn = store.write()?;
        let mut change = || -> Result<()> {
            let mut ids: Vec<_> =
                (0..rng.below(60)).map(|_| (id_key(rng.below(4500)), rng.below(2) > 0)).collect();
            txn.change_ids("c", &mut ids)?;
            for _ in 0..40 {
                let n = rng.below(900);
                match rng.below(3) {
                    0 => txn.put("a", &key(n), &vec![1; rng.below(9000) as usize]).map(drop)?,
                    1 => txn.put("a", &key(n), b"short").map(drop)?,
                    _ => txn.delete("a", &key(n)).map(drop)?,
                }
            }
            Ok(())
        };
        // Most commits wait for the disk, so only some of them run here.
        if change().is_ok() && rng.below(40) == 0 {
            let _ = txn.commit();
        }
    }
    Ok(())
}

/// The numbers of a file that passed the check are the same as the ones of a scan.
fn assert_counts(read: &ReadTxn, name: &str, rng: &mut Rng) {
    let tree = read.tree(name).unwrap();
    let mut keys = Vec::new();
    let mut range = tree.range(&[], None, Direction::Forward).unwrap();
    while let Some(entry) = range.next_entry().unwrap() {
        keys.push(entry.key().to_vec());
    }
    assert_eq!(tree.len(), keys.len() as u64);
    for _ in 0..4 {
        let n = rng.below(keys.len() as u64 + 1) as usize;
        assert_eq!(tree.key_at(n as u64).unwrap().as_ref(), keys.get(n));
        if let Some(key) = keys.get(n) {
            assert_eq!(tree.count(&[], Some(key)).unwrap(), n as u64);
            assert!(tree.get(key).unwrap().is_some());
        }
    }
}

fn scan(read: &ReadTxn, name: &str, direction: Direction) -> Result<()> {
    let mut range = read.tree(name)?.range(&[], None, direction)?;
    let mut entries = 0;
    while let Some(entry) = range.next_entry()? {
        let _ = entry.value();
        entries += 1;
        assert!(entries < 100_000, "a scan of a small file does not end");
    }
    Ok(())
}

fn content(store: &Store) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let read = store.read()?;
    let mut entries = Vec::new();
    for name in ["a", "b", "c"] {
        let mut range = read.tree(name)?.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            entries.push((entry.key().to_vec(), entry.value()?.to_vec()));
        }
    }
    Ok(entries)
}

#[test]
fn one_wrong_bit_in_any_page_never_gives_a_wrong_answer() {
    let db = TempDb::new("bits");
    let good = build(&db.path());
    let expected = content(&Store::open(db.path()).unwrap()).unwrap();
    let mut rng = Rng(11);
    // The number of reported errors for each kind of page: 1 leaf to 5 meta.
    let mut found = [0; 6];
    for id in 0..good.len() / PAGE_SIZE {
        for _ in 0..4 {
            let mut file = good.clone();
            file[id * PAGE_SIZE + rng.below(PAGE_SIZE as u64) as usize] ^= 1 << rng.below(8);
            std::fs::write(db.path(), &file).unwrap();
            let kind = usize::from(good[id * PAGE_SIZE + 4]);
            let Ok(store) = Store::open(db.path()) else {
                found[kind] += 1;
                continue;
            };
            if store.is_recovered() {
                // The store tells that it can be an older commit.
                assert_eq!(kind, 5, "page {id}");
                found[kind] += 1;
                store.check().unwrap();
                continue;
            }
            let is_damaged = store.check().is_err();
            found[kind] += u32::from(is_damaged);
            // A page that is free now can have any content.
            if let Ok(content) = content(&store) {
                assert!(content == expected, "page {id} gives a wrong answer");
            }
        }
    }
    assert!(found[1..].iter().all(|n| *n > 0), "a kind of page was not tested: {found:?}");
}

/// A branch with a wrong key sends a search to the wrong page, but a scan still finds everything.
#[test]
fn a_file_that_passes_the_check_finds_each_key() {
    let db = TempDb::new("separators");
    let good = build(&db.path());
    let branches: Vec<usize> =
        (0..good.len() / PAGE_SIZE).filter(|id| good[id * PAGE_SIZE + 4] == 2).collect();
    let mut rng = Rng(29);
    let mut reported = 0;
    for _ in 0..600 {
        let id = branches[rng.below(branches.len() as u64) as usize];
        let mut file = good.clone();
        let page = &mut file[id * PAGE_SIZE..][..PAGE_SIZE];
        let number = |at: usize| usize::from(u16::from_le_bytes([page[at], page[at + 1]]));
        let cell = number(24 + 2 * rng.below(number(6) as u64) as usize);
        // The keys start 10 to 22 bytes after the start of the cell.
        let at = cell + 10 + rng.below(number(cell) as u64 + 12) as usize;
        page[at.min(PAGE_SIZE - 1)] = rng.next() as u8;
        seal(&mut file, id);
        std::fs::write(db.path(), &file).unwrap();
        let store = Store::open(db.path()).unwrap();
        if store.check().is_err() {
            reported += 1;
            continue;
        }
        let read = store.read().unwrap();
        for name in ["a", "b", "c"] {
            let tree = read.tree(name).unwrap();
            let mut range = tree.range(&[], None, Direction::Forward).unwrap();
            while let Some(entry) = range.next_entry().unwrap() {
                assert!(
                    tree.get(entry.key()).unwrap().is_some(),
                    "page {id} hides a key of {name}"
                );
            }
        }
    }
    assert!(reported > 100, "{reported}");
}

#[test]
fn a_prepared_file_gives_an_error_and_not_a_crash() {
    let db = TempDb::new("hostile");
    let good = build(&db.path());
    let mut opened = 0;
    for seed in 1..=FILES {
        let mut rng = Rng(seed);
        let mut file = good.clone();
        damage(&mut file, &mut rng);
        std::fs::write(db.path(), &file).unwrap();
        // The test output shows the seed of a panic.
        println!("seed {seed}");
        opened += u64::from(use_file(&db.path(), &mut rng).is_ok());
    }
    assert!(opened > FILES / 10, "the damage must reach the code behind the open checks");
}

/// A wrong count gives wrong numbers in queries, so the check of a file must find each one.
#[test]
fn a_check_finds_each_wrong_count() {
    let db = TempDb::new("counts");
    let good = build(&db.path());
    // For each layout.
    let mut found = [0; 3];
    let is_good = |file: &[u8]| {
        std::fs::write(db.path(), file).unwrap();
        Store::open(db.path()).unwrap().check().is_ok()
    };
    for id in 0..good.len() / PAGE_SIZE {
        let page = id * PAGE_SIZE;
        let cells = u16::from_le_bytes([good[page + 6], good[page + 7]]);
        for cell in (0..usize::from(cells)).filter(|_| good[page + 4] == 2) {
            let slot = page + 24 + 2 * cell;
            let cell = page + usize::from(u16::from_le_bytes([good[slot], good[slot + 1]]));
            // The number of keys, and in a compact tree also the number of values.
            let counts = if good[page + 5] == 2 { &[10, 16][..] } else { &[10] };
            for at in counts.iter().map(|at| cell + at) {
                let mut file = good.clone();
                file[at] = file[at].wrapping_add(1);
                seal(&mut file, id);
                if is_good(&file) {
                    // Only a free page can have a wrong count, and there nothing else counts either.
                    file[page + 4] = 0;
                    seal(&mut file, id);
                    assert!(is_good(&file), "the count at {at} in page {id} was not checked");
                } else {
                    found[usize::from(good[page + 5])] += 1;
                }
            }
        }
    }
    assert!(found[1] >= 20 && found[2] >= 8, "the file has only {found:?} counts");
}
