//! Files that an attacker prepared. All checksums are correct and the content is wrong.
//!
//! Each operation must end with a result or an error: no panic, no endless loop, no huge
//! allocation. An error of the operating system is also correct, for a page that does not exist.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::path::Path;

use common::{Rng, TempDb};
use lobster_store::{Direction, PAGE_SIZE, Result, Store};

const FILES: u64 = if cfg!(debug_assertions) { 3000 } else { 30_000 };

fn crc32c(data: impl Iterator<Item = u8>) -> u32 {
    !data.fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0x82F6_3B78 & (crc & 1).wrapping_neg())
        })
    })
}

/// Writes the correct checksum of page `id`.
fn seal(file: &mut [u8], id: usize) {
    let page = &mut file[id * PAGE_SIZE..][..PAGE_SIZE];
    let crc = crc32c((id as u64).to_le_bytes().into_iter().chain(page[4..].iter().copied()));
    page[..4].copy_from_slice(&crc.to_le_bytes());
}

fn key(n: u64) -> Vec<u8> {
    format!("key {n:06} {}", "k".repeat(n as usize % 90)).into_bytes()
}

/// Makes a file with branches, large values and free pages.
fn build(path: &Path) -> Vec<u8> {
    let store = Store::create(path).unwrap();
    for round in 0..3 {
        let mut txn = store.write().unwrap();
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
        match rng.below(6) {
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
    let _ = store.check();
    let read = store.read()?;
    for name in ["a", "b"] {
        for direction in [Direction::Forward, Direction::Reverse] {
            let _ = scan(&read, name, direction);
        }
        if let Ok(tree) = read.tree(name) {
            let _ = tree.get(&key(rng.below(900)));
            let _ = tree.estimate(&key(rng.below(900)), None);
        }
    }
    drop(read);
    for _ in 0..3 {
        let mut txn = store.write()?;
        let mut change = || -> Result<()> {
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

fn scan(read: &lobster_store::ReadTxn, name: &str, direction: Direction) -> Result<()> {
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
    for name in ["a", "b"] {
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
