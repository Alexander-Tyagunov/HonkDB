//! Who keeps the lock of a database file, and until when.
//!
//! Two of these tests look alike and expect the opposite. The difference is who has the second handle:
//!
//! - A program that the process starts has a copy of the open file for a short time. The engine does
//!   not know this copy and never writes through it, so it must not keep the lock.
//! - A second user of the store, a snapshot or a backup belongs to the engine and still uses the file,
//!   so it must keep the lock. Without it, two programs could write.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::*;
use crate::Store;
use crate::test_dir::TestDir;

/// Looks as another program does.
fn is_locked(path: &Path) -> bool {
    matches!(Store::open(path), Err(Error::Locked))
}

/// The copy that a program has which starts now. The system sees no difference.
fn copy_for_a_program(file: &LockedFile) -> File {
    file.0.try_clone().unwrap()
}

#[test]
fn a_program_that_starts_does_not_keep_the_lock() {
    let dir = TestDir::new("lock-program");
    let path = dir.join("test.lobster");
    let file = open(&path, true).unwrap();
    let copy = copy_for_a_program(&file);
    let store = Store::create_in(Box::new(file), 16).unwrap();
    assert!(is_locked(&path));
    drop(store);
    let next = Store::open(&path).unwrap();
    // The end of the old copy does not take the lock from the next user.
    drop(copy);
    assert!(is_locked(&path));
    drop(next);
    assert!(!is_locked(&path));
}

/// Each write and sync looks if the file `path` still has its lock.
struct Watched {
    inner: Box<dyn Storage>,
    path: PathBuf,
    looks: Arc<AtomicU32>,
    panics: Arc<AtomicBool>,
}

impl Watched {
    fn look(&self) {
        assert!(is_locked(&self.path), "a write without the lock");
        self.looks.fetch_add(1, Ordering::Relaxed);
    }
}

impl Storage for Watched {
    fn size(&self) -> io::Result<u64> {
        self.inner.size()
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.inner.read_at(buf, offset)
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        self.look();
        assert!(!self.panics.load(Ordering::Relaxed), "this write panics on purpose");
        self.inner.write_at(buf, offset)
    }

    fn sync(&self) -> io::Result<()> {
        self.look();
        self.inner.sync()
    }

    /// The writes of a backup look at the file that the backup reads.
    fn for_copy(&self, file: Box<dyn Storage>) -> io::Result<Box<dyn Storage>> {
        let (path, looks) = (self.path.clone(), Arc::clone(&self.looks));
        Ok(Box::new(Self { inner: file, path, looks, panics: Arc::default() }))
    }
}

/// Opens a new database with [`Watched`].
fn watched(path: &Path) -> (Store, Arc<AtomicU32>, Arc<AtomicBool>) {
    drop(Store::create(path).unwrap());
    let looks: Arc<AtomicU32> = Arc::default();
    let panics: Arc<AtomicBool> = Arc::default();
    let watch = (path.to_owned(), Arc::clone(&looks), Arc::clone(&panics));
    let store = Store::open_with(path, 16, |inner| {
        let (path, looks, panics) = watch;
        Ok(Box::new(Watched { inner, path, looks, panics }))
    });
    (store.unwrap(), looks, panics)
}

#[test]
fn each_user_of_the_store_keeps_the_lock() {
    let dir = TestDir::new("lock-users");
    let (path, target) = (dir.join("test.lobster"), dir.join("copy.lobster"));
    let (first, looks, _) = watched(&path);
    let second = first.clone();
    drop(first);
    assert!(is_locked(&path), "a second user has the store");

    // Also the write and the sync of the meta page look.
    let mut txn = second.write().unwrap();
    txn.put("t", b"key", b"value").unwrap();
    txn.commit().unwrap();
    let after_commit = looks.load(Ordering::Relaxed);
    assert!(after_commit > 0);

    let copy = second.backup(&target).unwrap();
    assert!(looks.load(Ordering::Relaxed) > after_commit, "the backup did not look");
    let snapshot = second.read().unwrap();
    drop(second);
    assert!(is_locked(&path), "a snapshot reads the file");
    let value = snapshot.tree("t").unwrap().get(b"key").unwrap();
    assert_eq!(value.as_deref(), Some(&b"value"[..]));
    drop(snapshot);
    assert!(!is_locked(&path));

    // The copy is another file with its own lock.
    assert!(is_locked(&target));
    drop(copy);
    assert!(!is_locked(&target));
}

#[test]
fn a_panic_during_a_write_does_not_open_the_file_to_others() {
    let dir = TestDir::new("lock-panic");
    let path = dir.join("test.lobster");
    let (store, _, panics) = watched(&path);
    let mut txn = store.write().unwrap();
    txn.put("t", b"key", b"value").unwrap();
    panics.store(true, Ordering::Relaxed);
    assert!(catch_unwind(AssertUnwindSafe(|| txn.commit())).is_err());
    assert!(is_locked(&path), "the store is still open");
    drop(store);
    Store::open(&path).unwrap().check().unwrap();
}

#[test]
fn an_open_that_fails_gives_the_lock_back() {
    let dir = TestDir::new("lock-error");
    let path = dir.join("test.lobster");
    drop(Store::create(&path).unwrap());
    let wrong_key = |_: Box<dyn Storage>| -> Result<Store> { Err(Error::WrongKey) };
    let damaged = |file: Box<dyn Storage>| -> Result<Store> {
        file.write_at(&[7; 2 * PAGE_SIZE], 0)?;
        Store::open_in(file, 16)
    };
    let opens: [&dyn Fn(Box<dyn Storage>) -> Result<Store>; 2] = [&wrong_key, &damaged];
    for finish in opens {
        let file = open(&path, false).unwrap();
        let _copy = copy_for_a_program(&file);
        assert!(finish(Box::new(file)).is_err());
        assert!(!is_locked(&path));
    }
}
