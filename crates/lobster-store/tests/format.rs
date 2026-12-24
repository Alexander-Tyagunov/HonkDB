//! The version and the list of features in the meta pages, and the rebuild that changes them.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;
#[allow(dead_code, reason = "this test never cuts the power")]
#[path = "common/disk.rs"]
mod disk;

use common::{Rng, TempDb, seal};
use disk::{Disk, Step};
use lobster_store::{Direction, Error, Feature, PAGE_SIZE, Store};

/// The fields of a meta page, after the header and the magic bytes.
const VERSION: usize = 24 + 8;
const FEATURES: usize = 24 + 36;

fn put(store: &Store, key: &str) {
    let mut txn = store.write().unwrap();
    txn.put("t", key.as_bytes(), b"value").unwrap();
    txn.commit().unwrap();
}

/// The bytes of a database with two commits. The newest one is in page 1.
fn file() -> Vec<u8> {
    let disk = Disk::new(Vec::new(), 1);
    let store = Store::create_in(Box::new(disk.clone()), 16).unwrap();
    put(&store, "a");
    put(&store, "b");
    put(&store, "c");
    disk.unsafe_state().0
}

fn newest(file: &[u8]) -> usize {
    let txid =
        |slot: usize| u64::from_le_bytes(file[slot * PAGE_SIZE + 8..][..8].try_into().unwrap());
    usize::from(txid(1) > txid(0))
}

/// Writes the two lists: the features that a program must know, and the ones that it can ignore.
fn set_features(file: &mut [u8], slot: usize, required: &str, optional: &str) {
    let mut at = slot * PAGE_SIZE + FEATURES;
    for names in [required, optional] {
        file[at..at + 2].copy_from_slice(&(names.len() as u16).to_le_bytes());
        file[at + 2..][..names.len()].copy_from_slice(names.as_bytes());
        at += 2 + names.len();
    }
    seal(file, slot);
}

fn set_version(file: &mut [u8], slot: usize, version: u32) {
    file[slot * PAGE_SIZE + VERSION..][..4].copy_from_slice(&version.to_le_bytes());
    seal(file, slot);
}

fn open(file: &[u8]) -> Result<Store, Error> {
    Store::open_in(Box::new(Disk::new(file.to_vec(), 1)), 16)
}

fn content(store: &Store, tree: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let read = store.read().unwrap();
    let mut range = read.tree(tree).unwrap().range(&[], None, Direction::Forward).unwrap();
    let mut entries = Vec::new();
    while let Some(entry) = range.next_entry().unwrap() {
        entries.push((entry.key().to_vec(), entry.value().unwrap().to_vec()));
    }
    entries
}

/// Only one of the two pages needs the newer program, after the first commit with a new feature.
/// The other page is valid, but to use it would lose the last commit without a word.
#[test]
fn a_file_with_an_unknown_feature_does_not_open() {
    for slot in [0, 1] {
        let mut file = file();
        set_features(&mut file, slot, "choices time_travel", "");
        let error = open(&file).map(|_| ()).unwrap_err();
        assert!(matches!(&error, Error::UnknownFeature(name) if name == "time_travel"));
        assert!(error.to_string().contains("'time_travel'"), "{error}");
    }
}

#[test]
fn a_file_of_a_newer_version_does_not_open() {
    for slot in [0, 1] {
        let mut file = file();
        set_version(&mut file, slot, 3);
        assert!(matches!(open(&file), Err(Error::UnsupportedVersion(3))));
    }
}

#[test]
fn a_damaged_list_of_features_is_damage() {
    for names in ["\u{1b}[2J", "Choices", "a/b", &"x".repeat(41)] {
        let mut file = file();
        for slot in [0, 1] {
            set_features(&mut file, slot, names, "");
        }
        assert!(matches!(open(&file), Err(Error::Corrupt(_))), "{names:?}");
    }
    let mut file = file();
    for slot in [0, 1] {
        file[slot * PAGE_SIZE + FEATURES..][..2].copy_from_slice(&u16::MAX.to_le_bytes());
        seal(&mut file, slot);
    }
    assert!(matches!(open(&file), Err(Error::Corrupt(_))));
}

/// This program does not keep the data of an optional feature up to date. Its first commit thus
/// removes the name, and a newer program builds that data again.
#[test]
fn an_unknown_optional_feature_ends_with_the_first_commit() {
    let mut file = file();
    for slot in [0, 1] {
        set_features(&mut file, slot, "choices", "sketches");
    }
    let disk = Disk::new(file.clone(), 1);
    let store = Store::open_in(Box::new(disk.clone()), 16).unwrap();
    assert_eq!(store.features(), [Feature::Choices]);
    put(&store, "d");

    // The write that makes the opened commit durable must not change it: a power cut in the middle
    // of different bytes would damage a commit that was safe.
    let slot = newest(&file);
    let same = file[slot * PAGE_SIZE..][..PAGE_SIZE].to_vec();
    assert!(
        matches!(&disk.log()[0], Step::Write(at, bytes) if *at == slot * PAGE_SIZE && *bytes == same)
    );
    let after = disk.unsafe_state().0;
    let slot = newest(&after);
    let text = String::from_utf8_lossy(&after[slot * PAGE_SIZE..][..PAGE_SIZE]).into_owned();
    assert!(text.contains("choices") && !text.contains("sketches"));
}

#[test]
fn a_feature_stays_in_the_file() {
    let db = TempDb::new("feature");
    let store = Store::create(db.path()).unwrap();
    assert_eq!(store.features(), []);

    // A transaction that is not committed changes nothing.
    let mut txn = store.write().unwrap();
    txn.use_feature(Feature::Choices).unwrap();
    txn.put("t", b"a", b"").unwrap();
    drop(txn);
    assert_eq!(store.features(), []);

    let mut txn = store.write().unwrap();
    txn.use_feature(Feature::Choices).unwrap();
    txn.put("t", b"a", b"").unwrap();
    txn.commit().unwrap();
    put(&store, "b");
    put(&store, "c");
    drop(store);

    let store = Store::open(db.path()).unwrap();
    assert_eq!(store.features(), [Feature::Choices]);
    let (backup, rebuilt) = (TempDb::new("feature-backup"), TempDb::new("feature-rebuilt"));
    assert_eq!(store.backup(backup.path()).unwrap().features(), [Feature::Choices]);
    assert_eq!(store.rebuild(rebuilt.path(), |_| false).unwrap().features(), [Feature::Choices]);
}

#[test]
fn format_1_stays_until_a_rebuild() {
    let mut file = file();
    for slot in [0, 1] {
        set_version(&mut file, slot, 1);
    }
    let disk = Disk::new(file, 1);
    let store = Store::open_in(Box::new(disk.clone()), 16).unwrap();
    assert!(store.is_old_format());
    let mut txn = store.write().unwrap();
    assert!(matches!(txn.use_feature(Feature::Choices), Err(Error::OldFormat(Feature::Choices))));
    // A server asks this for each request, so it must not wait for the writer.
    assert!(store.is_old_format());
    drop(txn);
    put(&store, "d");
    put(&store, "e");
    let old = disk.unsafe_state().0;
    for slot in [0, 1] {
        assert_eq!(old[slot * PAGE_SIZE + VERSION], 1);
        assert!(old[slot * PAGE_SIZE + FEATURES..][..100].iter().all(|byte| *byte == 0));
    }

    let steps = disk.steps();
    let db = TempDb::new("format-1");
    let new = store.rebuild(db.path(), |_| false).unwrap();
    assert_eq!(disk.steps(), steps, "a rebuild must not write to the old file");
    assert!(!new.is_old_format());
    assert_eq!(content(&new, "t"), content(&store, "t"));
    assert_eq!(content(&new, "t").len(), 5);
}

#[test]
fn a_rebuild_keeps_the_content_and_gives_back_space() {
    let (old, new) = (TempDb::new("rebuild-old"), TempDb::new("rebuild-new"));
    let store = Store::create(old.path()).unwrap();
    let mut rng = Rng(5);
    // More than one batch, in random order, with large values, and then many deletes.
    let mut txn = store.write().unwrap();
    for i in 0..40_000u32 {
        let len = if i % 500 == 0 { 20_000 } else { rng.below(1000) };
        let tree = ["a", "b", "index/1/2"][rng.below(3) as usize];
        let len = if tree.starts_with("index/") { 0 } else { len as usize };
        txn.put(tree, &rng.next().to_be_bytes(), &vec![i as u8; len]).unwrap();
    }
    txn.commit().unwrap();
    let mut txn = store.write().unwrap();
    for (key, _) in content(&store, "b") {
        txn.delete("b", &key).unwrap();
    }
    txn.commit().unwrap();

    let copy = store.rebuild(new.path(), |name| name.starts_with("index/")).unwrap();
    let report = copy.check().unwrap();
    assert_eq!(copy.features(), [Feature::CompactIndexes]);
    for tree in ["a", "b", "index/1/2"] {
        assert_eq!(content(&copy, tree), content(&store, tree));
        let len = |store: &Store| store.read().unwrap().tree(tree).unwrap().len();
        assert_eq!(len(&copy), len(&store));
    }
    assert!(copy.size() * 10 < store.size() * 7, "{} of {}", copy.size(), store.size());
    assert!(report.free * 20 < report.live, "{report:?}");
    drop(copy);

    // The file of another person stays as it is.
    let before = std::fs::read(new.path()).unwrap();
    assert!(store.rebuild(new.path(), |_| false).is_err());
    assert!(std::fs::read(new.path()).unwrap() == before);
}
