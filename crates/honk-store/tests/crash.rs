//! Kills a writer process, damages files, and checks what the store recovers.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use common::TempDb;
use honk_store::{Direction, Error, PAGE_SIZE, Store};

const CHILD_PATH: &str = "HONK_CRASH_CHILD";
const KEYS: u64 = 400;

/// Commit `n` writes `n` to all keys. A mix of values shows a commit that is not atomic.
fn write_generation(store: &Store, n: u64) {
    let mut txn = store.write().unwrap();
    for key in 0..KEYS {
        let mut value = n.to_be_bytes().to_vec();
        value.resize(8 + ((key * 37 + n * 11) % 1500) as usize, 0);
        txn.put("t", &key.to_be_bytes(), &value).unwrap();
    }
    txn.commit().unwrap();
}

/// Returns the generation in the file. All keys must agree.
fn read_generation(store: &Store) -> u64 {
    let snapshot = store.read().unwrap();
    let tree = snapshot.tree("t").unwrap();
    let mut range = tree.range(&[], None, Direction::Forward).unwrap();
    let (mut generation, mut keys) = (None, 0);
    while let Some(entry) = range.next_entry().unwrap() {
        let n = u64::from_be_bytes(entry.value().unwrap()[..8].try_into().unwrap());
        assert_eq!(*generation.get_or_insert(n), n, "a commit is not atomic");
        keys += 1;
    }
    assert!(keys == 0 || keys == KEYS);
    generation.unwrap_or(0)
}

/// This is not a test. The crash test starts it as a child process.
#[test]
#[ignore = "the crash test runs this in a child process"]
fn crash_child() {
    let Ok(path) = std::env::var(CHILD_PATH) else { return };
    let store = Store::open(path).unwrap();
    let mut n = read_generation(&store);
    loop {
        n += 1;
        write_generation(&store, n);
        let mut out = std::io::stdout().lock();
        writeln!(out, "committed {n}").unwrap();
        out.flush().unwrap();
    }
}

/// Runs the child until it reports `commits` commits, waits `delay_us`, and kills it.
fn run_and_kill(path: &Path, commits: usize, delay_us: u64) -> u64 {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--ignored", "--nocapture"])
        // Nothing else of the person who runs the tests.
        .env_clear()
        .env(CHILD_PATH, path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut reported = lines.filter_map(|line| {
        let line = line.unwrap();
        line.rsplit_once("committed ").map(|(_, n)| n.parse::<u64>().unwrap())
    });
    let mut last = reported.by_ref().nth(commits - 1).expect("the child stopped early");
    std::thread::sleep(std::time::Duration::from_micros(delay_us));
    child.kill().unwrap();
    child.wait().unwrap();
    // The child can report more commits before the signal arrives.
    if let Some(n) = reported.last() {
        last = n;
    }
    last
}

#[test]
fn a_killed_writer_loses_no_commit_and_no_page() {
    let db = TempDb::new("kill");
    drop(Store::create(db.path()).unwrap());
    for round in 0..12 {
        let reported = run_and_kill(&db.path(), 1 + round % 3, round as u64 * 700);
        let store = Store::open(db.path()).unwrap();
        let found = read_generation(&store);
        assert!(found == reported || found == reported + 1, "{found} after {reported}");
        store.check().unwrap();
    }
}

#[test]
fn a_torn_meta_page_falls_back_to_the_previous_commit() {
    let db = TempDb::new("torn");
    let store = Store::create(db.path()).unwrap();
    for n in 1..=7 {
        write_generation(&store, n);
    }
    let newest = store.read().unwrap().txid() % 2;
    drop(store);

    let mut file = std::fs::File::options().write(true).open(db.path()).unwrap();
    file.seek(SeekFrom::Start(newest * PAGE_SIZE as u64 + 30)).unwrap();
    file.write_all(&[0xFF; 100]).unwrap();
    drop(file);

    let store = Store::open(db.path()).unwrap();
    assert!(store.is_recovered());
    assert_eq!(read_generation(&store), 6);
    store.check().unwrap();
    write_generation(&store, 8);
    assert_eq!(read_generation(&store), 8);
    store.check().unwrap();
}

#[test]
fn a_flipped_bit_is_reported_and_not_returned() {
    let db = TempDb::new("flip");
    let store = Store::create(db.path()).unwrap();
    write_generation(&store, 1);
    drop(store);

    let mut bytes = Vec::new();
    std::fs::File::open(db.path()).unwrap().read_to_end(&mut bytes).unwrap();
    // The first data page is a leaf of the tree.
    bytes[2 * PAGE_SIZE + PAGE_SIZE - 1] ^= 1;
    std::fs::write(db.path(), bytes).unwrap();

    let result = Store::open(db.path()).and_then(|store| store.check());
    assert!(matches!(result, Err(Error::Corrupt(_))), "{result:?}");
}

#[test]
fn a_second_open_is_refused() {
    let db = TempDb::new("lock");
    let _store = Store::create(db.path()).unwrap();
    assert!(matches!(Store::open(db.path()), Err(Error::Locked)));
}

/// A transaction can add pages at the end of the file and drop them before the commit. The file must
/// then still have each page that its meta page counts, or the next open goes back a commit.
#[test]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
fn a_commit_survives_dropped_pages_at_the_end_of_the_file() {
    let db = TempDb::new("dropped-pages");
    let store = Store::create(db.path()).unwrap();
    for round in 0..20u32 {
        let mut txn = store.write().unwrap();
        txn.put("t", &round.to_be_bytes(), b"stays").unwrap();
        txn.put("t", b"large", &vec![1; 40_000 * (round as usize + 1)]).unwrap();
        txn.delete("t", b"large").unwrap();
        txn.commit().unwrap();
        let copy = TempDb::new("dropped-pages-copy");
        std::fs::copy(db.path(), copy.path()).unwrap();
        let copy = Store::open(copy.path()).unwrap();
        assert!(!copy.is_recovered(), "round {round}: the last commit is lost");
        copy.check().unwrap();
        assert_eq!(copy.read().unwrap().tree("t").unwrap().len(), u64::from(round) + 1);
    }
}
