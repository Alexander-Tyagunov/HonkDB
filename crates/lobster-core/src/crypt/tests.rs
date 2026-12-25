#[allow(dead_code, reason = "these tests need only random numbers")]
#[path = "../../../lobster-store/tests/common/mod.rs"]
mod common;
#[allow(dead_code, reason = "these tests do not need all of it")]
#[path = "../../../lobster-store/tests/common/disk.rs"]
mod disk;
#[path = "../../../test_dir.rs"]
mod test_dir;

use std::collections::BTreeMap;

use common::Rng;
use disk::{Disk, Fault, Step, cut, write};
use lobster_store::{Direction, Feature, Store};
use test_dir::TestDir;

use super::*;
use crate::{Database, Field, QueryOptions, Type, Value};

fn bytes(text: &str) -> Vec<u8> {
    let digit = |c: u8| char::from(c).to_digit(16).unwrap() as u8;
    text.as_bytes().chunks(2).map(|pair| digit(pair[0]) * 16 + digit(pair[1])).collect()
}

/// RFC 8452, appendix C.2, cases without and with additional data.
#[test]
fn the_cipher_gives_the_results_of_rfc_8452() {
    let key: [u8; KEY] = std::array::from_fn(|i| u8::from(i == 0));
    let nonce: [u8; NONCE] = std::array::from_fn(|i| u8::from(i == 0) * 3);
    for (aad, text, result) in [
        ("", "", "07f5f4169bbf55a8400cd47ea6fd400f"),
        ("", "0100000000000000", "c2ef328e5c71c83b843122130f7364b761e0b97427e3df28"),
        ("01", "0200000000000000", "1de22967237a813291213f267e3b452f02d01ae33e4ec854"),
    ] {
        let mut sealed = bytes(result);
        let cipher = cipher(&key).unwrap();
        let opened = cipher.open_in_place(Nonce::from(&nonce), Aad::from(bytes(aad)), &mut sealed);
        assert_eq!(opened.unwrap()[..], bytes(text)[..]);
    }
}

/// The test vector for Argon2id in RFC 9106, section 5.3.
#[test]
fn the_password_function_gives_the_result_of_rfc_9106() {
    let params = argon2::ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .data(argon2::AssociatedData::new(&[4; 12]).unwrap())
        .build()
        .unwrap();
    let function =
        Argon2::new_with_secret(&[3; 8], Algorithm::Argon2id, Version::V0x13, params).unwrap();
    let mut out = [0; KEY];
    function.hash_password_into(&[1; 32], &[2; 16], &mut out).unwrap();
    let expected = "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659";
    assert_eq!(out[..], bytes(expected)[..]);
}

fn some_key() -> Secret {
    Secret::Key(random::<KEY>().unwrap())
}

#[test]
fn a_changed_envelope_never_gives_the_key() {
    let secret = some_key();
    let key = random::<KEY>().unwrap();
    let wrapped = Wrapped::new(&secret, &[7; 16], &key).unwrap();
    assert_eq!(wrapped.data_key(&secret).unwrap().unwrap()[..], key[..]);
    assert!(wrapped.data_key(&some_key()).unwrap().is_none());
    for at in 0..Wrapped::LEN {
        let mut changed = Wrapped(wrapped.0);
        changed.0[at] ^= 1;
        assert!(changed.data_key(&secret).unwrap().is_none(), "byte {at}");
    }
}

#[test]
fn the_numbers_in_a_file_cannot_take_much_memory() {
    let secret = Secret::password("a password for a test");
    let wrapped = Wrapped::new(&secret, &[7; 16], &[1; KEY]).unwrap();
    for (at, number) in [(2, MAX_MEMORY_KIB + 1), (6, MAX_PASSES + 1), (10, u32::MAX), (2, 0)] {
        let mut changed = Wrapped(wrapped.0);
        changed.0[at..at + 4].copy_from_slice(&number.to_le_bytes());
        assert!(changed.owner_key(&secret).unwrap().is_none());
    }
}

/// A small cache, so that most reads go to the disk.
const CACHE: usize = 16;

type Model = BTreeMap<Vec<u8>, Vec<u8>>;

fn create_on(disk: &Disk, secret: &Secret) -> Store {
    Store::create_in(create(Box::new(disk.clone()), Some(secret)).unwrap(), CACHE).unwrap()
}

fn open_on(disk: &Disk, secret: &Secret) -> lobster_store::Result<Store> {
    Store::open_in(open(Box::new(disk.clone()), Some(secret))?, CACHE)
}

fn commit(store: &Store, model: &mut Model, rng: &mut Rng) {
    let mut txn = store.write().unwrap();
    for _ in 0..1 + rng.below(12) {
        let key = format!("key {:03}", rng.below(300)).into_bytes();
        if rng.below(3) == 0 {
            txn.delete("t", &key).unwrap();
            model.remove(&key);
        } else {
            // The longest values without an overflow page, and long chains.
            let len = if rng.below(4) == 0 { 4000 + rng.below(9000) } else { rng.below(1030) };
            let value = vec![rng.below(250) as u8; len as usize];
            txn.put("t", &key, &value).unwrap();
            model.insert(key, value);
        }
    }
    let mut ids = Vec::new();
    for _ in 0..rng.below(200) {
        let entry = [&b"id a\0"[..], &rng.below(4000).to_be_bytes()].concat();
        let add = rng.below(3) > 0;
        if add {
            model.insert(entry.clone(), Vec::new());
        } else {
            model.remove(&entry);
        }
        ids.push((entry, add));
    }
    txn.use_feature(Feature::CompactIndexes).unwrap();
    txn.change_ids("ids", &mut ids).unwrap();
    txn.commit().unwrap();
}

fn content(store: &Store) -> Model {
    store.check().unwrap();
    let snapshot = store.read().unwrap();
    let mut model = Model::new();
    for name in ["t", "ids"] {
        let tree = snapshot.tree(name).unwrap();
        let mut range = tree.range(&[], None, Direction::Forward).unwrap();
        while let Some(entry) = range.next_entry().unwrap() {
            model.insert(entry.key().to_vec(), entry.value().unwrap().to_vec());
        }
    }
    model
}

/// Calls `visit` with the number of finished steps and the bytes after a power cut there.
fn each_cut(log: &[Step], rng: &mut Rng, mut visit: impl FnMut(usize, Disk, &mut Rng)) {
    let (mut durable, mut pending) = (Vec::new(), Vec::new());
    for (step, event) in log.iter().enumerate() {
        match event {
            Step::Write(offset, bytes) => pending.push((*offset, bytes.clone())),
            Step::Sync => {
                for (offset, bytes) in pending.drain(..) {
                    write(&mut durable, offset, &bytes);
                }
            }
        }
        for _ in 0..4 {
            let bytes = cut(&durable, &pending, rng);
            visit(step + 1, Disk::new(bytes, rng.next()), rng);
        }
    }
}

#[test]
fn a_power_cut_at_each_step_keeps_the_last_or_the_previous_commit() {
    let more = std::env::var("LOBSTER_MORE").map_or(1, |n| n.parse::<u64>().unwrap());
    for seed in 1..=3 * more {
        let (mut rng, secret) = (Rng(seed * 7919), some_key());
        let disk = Disk::new(Vec::new(), seed);
        let store = create_on(&disk, &secret);
        let mut model = Model::new();
        let mut states = vec![(disk.steps(), Model::new())];
        for _ in 0..30 {
            commit(&store, &mut model, &mut rng);
            if disk.steps() > states[states.len() - 1].0 {
                states.push((disk.steps(), model.clone()));
            }
        }
        each_cut(&disk.log(), &mut rng, |step, disk, rng| {
            if step < states[0].0 {
                return;
            }
            let last = states.partition_point(|(steps, _)| *steps <= step) - 1;
            let next = (last + 1).min(states.len() - 1);
            let store = open_on(&disk, &secret).unwrap_or_else(|e| panic!("step {step}: {e}"));
            let mut found = content(&store);
            assert!([&states[last].1, &states[next].1].contains(&&found), "step {step}");
            // The first commit after a cut writes the meta page again. A second cut must be safe.
            if step % 7 == 0 {
                commit(&store, &mut found, rng);
                drop(store);
                let disk = Disk::new(disk.cut(rng), 1);
                assert_eq!(content(&open_on(&disk, &secret).unwrap()), found);
            }
        });
    }
}

#[test]
fn a_power_cut_in_a_change_of_the_secret_leaves_one_secret() {
    let (old, new) = (some_key(), some_key());
    let disk = Disk::new(Vec::new(), 1);
    let (mut rng, mut model) = (Rng(5), Model::new());
    let store = create_on(&disk, &old);
    commit(&store, &mut model, &mut rng);
    drop(store);
    let start = disk.steps();
    drop(change(Box::new(disk.clone()), &old, &new).unwrap());
    let end = disk.steps();

    let mut seen = [false; 2];
    each_cut(&disk.log(), &mut rng, |step, disk, rng| {
        if step < start {
            return;
        }
        let secrets = [&old, &new];
        let works = secrets.map(|secret| open_on(&disk, secret).is_ok());
        assert!(works[0] != works[1], "step {step}: {works:?}");
        assert!(step < end || works[1]);
        let i = usize::from(works[1]);
        seen[i] = true;
        // Opening finished the change, so no copy of the other secret is left.
        let bytes = disk.cut(rng);
        for slot in 0..2 {
            let page = bytes[slot * PAGE_SIZE..][..PAGE_SIZE].try_into().unwrap();
            let (_, wrapped) = read_envelope(slot as u64, page).unwrap();
            let wrapped = Wrapped(wrapped.try_into().unwrap());
            assert!(wrapped.data_key(secrets[1 - i]).unwrap().is_none());
        }
        assert_eq!(content(&open_on(&disk, secrets[i]).unwrap()), model);
    });
    assert_eq!(seen, [true, true]);
}

#[test]
fn a_changed_or_moved_page_is_an_error() {
    let secret = some_key();
    let mut rng = Rng(11);
    let make = |rng: &mut Rng| {
        let disk = Disk::new(Vec::new(), 1);
        let (mut before, mut model) = (Model::new(), Model::new());
        let store = create_on(&disk, &secret);
        for _ in 0..8 {
            before.clone_from(&model);
            commit(&store, &mut model, rng);
        }
        drop(store);
        (disk.cut(rng), [before, model])
    };
    let (good, states) = make(&mut rng);
    let (other, _) = make(&mut rng);
    let check = |bytes: Vec<u8>, what: &str| {
        // A free page can change without harm, and without the newest meta page the file has the commit
        // before it. Other content is never right.
        match open_on(&Disk::new(bytes, 1), &secret).and_then(|store| {
            store.check()?;
            Ok(store)
        }) {
            Ok(store) => {
                assert!(states.contains(&content(&store)), "{what}");
                false
            }
            Err(StoreError::Corrupt(_) | StoreError::WrongKey) => true,
            Err(error) => panic!("{what}: {error}"),
        }
    };
    let pages = good.len() / PAGE_SIZE;
    let mut errors = 0;
    for id in 2..pages {
        let at = id * PAGE_SIZE;
        for bit in [0, rng.below(8 * PAGE_SIZE as u64) as usize, 8 * PAGE_SIZE - 1] {
            let mut bytes = good.clone();
            bytes[at + bit / 8] ^= 1 << (bit % 8);
            errors += usize::from(check(bytes, "a changed bit"));
        }
        let mut bytes = good.clone();
        bytes.copy_within(at..at + PAGE_SIZE, 2 * PAGE_SIZE + (id + 1) % (pages - 2) * PAGE_SIZE);
        errors += usize::from(check(bytes, "a moved page"));
        if other.len() >= at + PAGE_SIZE {
            let mut bytes = good.clone();
            bytes[at..at + PAGE_SIZE].copy_from_slice(&other[at..at + PAGE_SIZE]);
            errors += usize::from(check(bytes, "a page of another file"));
        }
        let mut bytes = good.clone();
        bytes[at..at + PAGE_SIZE].fill(0);
        errors += usize::from(check(bytes, "a page without content"));
    }
    assert!(errors > pages, "only {errors} errors in {pages} pages");
    assert!(good.windows(4).all(|text| text != b"key "));
}

/// Reads all pages of a database that no program has open, without their encryption.
fn has_text(path: &Path, secret: Option<&Secret>, text: &[u8]) -> bool {
    let storage = open(Box::new(fs::File::open(path).unwrap()), secret).unwrap();
    let mut bytes = vec![0; storage.size().unwrap() as usize];
    storage.read_at(&mut bytes, 0).unwrap();
    bytes.windows(text.len()).any(|part| part == text)
}

/// Removes texts in each way that the engine has. A new backup and an upgraded file have none of them.
#[test]
fn a_new_backup_has_no_removed_text() {
    const MARK: &str = "<mark of a test>";
    let secret = some_key();
    for secret in [None, Some(&secret)] {
        let dir = TestDir::new("removed-text");
        let [path, copy] = ["a.lobster", "b.lobster"].map(|name| dir.join(name));
        let db = Database::create_with_history_as(&path, secret).unwrap();
        let ids = db
            .change_alone(|writer| {
                let fields = ["name", "note"].map(|name| Field::new(name, Type::String));
                let [name, note] = fields;
                writer.create_collection("items", vec![name.indexed(), note])?;
                for n in 0..300 {
                    let name = Value::Str(format!("item {n}").into());
                    writer.insert("items", None, &[name, Value::Str("a note".into())])?;
                }
                // The last text needs pages of its own.
                let texts = [MARK.to_owned(), MARK.to_owned(), MARK.to_owned(), MARK.repeat(600)];
                let insert = |(n, note): (usize, String)| {
                    let name = Value::Str(format!("removed {n} {MARK}").into());
                    writer.insert("items", None, &[name, Value::Str(note.into())])
                };
                texts.into_iter().enumerate().map(insert).collect::<crate::Result<Vec<_>>>()
            })
            .unwrap();
        let backup = || {
            db.backup(&copy).unwrap();
            let opened = Database::open_as(&copy, secret, 1 << 20).unwrap();
            opened.check().unwrap();
            let rows = opened.query("items | agg count()", &QueryOptions::default()).unwrap().rows;
            drop(opened);
            let found = has_text(&copy, secret, MARK.as_bytes());
            fs::remove_file(&copy).unwrap();
            (rows[0][0].to_string(), found)
        };
        assert_eq!(backup(), ("304".into(), true));

        // The first value goes to the history, and the purge takes it from there.
        let short = [(0, Value::Str("short".into())), (1, Value::Null)];
        db.change_alone(|writer| writer.update("items", ids[0], &short)).unwrap();
        db.change_alone(|writer| writer.purge("items", ids[0])).unwrap();
        db.change_alone(|writer| writer.purge("items", ids[3])).unwrap();
        // The others stay in the history until it ends.
        db.change_alone(|writer| writer.update("items", ids[1], &short)).unwrap();
        db.change_alone(|writer| writer.delete("items", ids[2])).unwrap();
        assert_eq!(backup(), ("301".into(), true));
        db.change_alone(|writer| writer.set_history(None)).unwrap();
        assert_eq!(backup(), ("301".into(), false));

        drop(db);
        Database::upgrade_as(&path, secret).unwrap();
        assert!(!has_text(&path, secret, MARK.as_bytes()));
        Database::open_as(&path, secret, 1 << 20).unwrap().check().unwrap();
    }
}

#[test]
fn a_failed_operation_is_an_error() {
    let secret = some_key();
    for fault in [Fault::Read, Fault::Write, Fault::Sync] {
        for count in 0..12 {
            let disk = Disk::new(Vec::new(), 3);
            drop(create_on(&disk, &secret));
            disk.fail(fault, count);
            let result = change(Box::new(disk.clone()), &secret, &some_key());
            assert!(result.is_err() || disk.take_fault(), "{fault:?} {count}");
        }
    }
}
