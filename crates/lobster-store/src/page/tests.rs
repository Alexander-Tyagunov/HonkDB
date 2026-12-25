//! The bytes of a page that no content uses are zeros, in the file and in a copy.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use super::*;
use crate::freelist::Freelist;
use crate::meta::FIRST_DATA_PAGE;
use crate::{Direction, Feature, Store, WriteTxn};

#[path = "../../../test_dir.rs"]
mod test_dir;

use test_dir::TestDir;

/// It is in each value and key that a test removes, and in nothing else.
const MARK: &[u8] = b"<mark of a test>";

fn marked(start: &str, len: usize) -> Vec<u8> {
    let mut bytes = start.as_bytes().to_vec();
    while bytes.len() < len {
        bytes.extend_from_slice(MARK);
    }
    bytes
}

fn has_mark(bytes: &[u8]) -> bool {
    bytes.windows(MARK.len()).any(|part| part == MARK)
}

/// The number of bytes that are not zero and that no content uses. It does not call `clear_unused`.
fn old_bytes(page: &Page) -> usize {
    let (start, end) = match page.0[4] {
        1 | 2 => (HEADER + page.count() * SLOT, page.heap_start()),
        _ => (HEADER + page.count(), PAGE_SIZE),
    };
    page.0[start..end].iter().filter(|byte| **byte != 0).count()
        + if page.0[4] < 3 { page.garbage() } else { 0 }
}

/// The pages of the last commit, without the free ones.
fn pages_in_use(store: &Store) -> Vec<Page> {
    let meta = store.lock_writer().meta;
    let file = &store.disk().file;
    let free = Freelist::load(file, &meta).unwrap();
    let pending = free.pending.iter().flat_map(|batch| &batch.pages);
    let unused: HashSet<_> = free.reusable.iter().chain(pending).copied().collect();
    let used = (FIRST_DATA_PAGE..meta.page_count).filter(|id| !unused.contains(id));
    used.map(|id| file.read(id).unwrap()).collect()
}

type Model = BTreeMap<(&'static str, Vec<u8>), Vec<u8>>;

const TREES: [&str; 3] = ["values", "keys", "ids"];

fn content(store: &Store) -> Model {
    let read = store.read().unwrap();
    let mut model = Model::new();
    for name in TREES {
        let tree = read.tree(name).unwrap();
        let mut range = tree.range(&[], None, Direction::Forward).unwrap();
        while let Some(entry) = range.next_entry().unwrap() {
            model.insert((name, entry.key().to_vec()), entry.value().unwrap().to_vec());
        }
    }
    model
}

/// Makes a copy, compares it, and opens it again as a restore does. Returns the bytes of the file.
fn copy(store: &Store, path: &Path) -> Vec<u8> {
    let copy = store.backup(path).unwrap();
    copy.check().unwrap();
    assert_eq!(content(&copy), content(store));
    assert_eq!(pages_in_use(&copy).iter().map(old_bytes).sum::<usize>(), 0);
    drop(copy);
    let bytes = std::fs::read(path).unwrap();
    let copy = Store::open(path).unwrap();
    let mut txn = copy.write().unwrap();
    txn.put("values", b"after", b"a restore").unwrap();
    txn.commit().unwrap();
    copy.check().unwrap();
    drop(copy);
    std::fs::remove_file(path).unwrap();
    bytes
}

fn change(store: &Store, work: impl FnOnce(&mut WriteTxn<'_>)) {
    let mut txn = store.write().unwrap();
    work(&mut txn);
    txn.commit().unwrap();
}

fn key(n: u32) -> Vec<u8> {
    format!("key {n:04}").into_bytes()
}

/// The number is before the mark, so a branch needs only the number to find the page.
fn marked_key(n: u32) -> Vec<u8> {
    marked(&format!("key {n:04} "), 60)
}

/// The changes of the list of ids with the mark in its value.
fn ids(add: bool) -> Vec<(Vec<u8>, bool)> {
    let value = [&marked("id ", 40)[..], b"\0"].concat();
    (0..50_u64).map(|id| ([&value[..], &id.to_be_bytes()].concat(), add)).collect()
}

/// Replaces a value that is there.
fn replace(txn: &mut WriteTxn<'_>, n: u32, value: &[u8]) {
    assert!(!txn.put("values", &key(n), value).unwrap());
}

/// A name, what writes the mark, and what removes it.
type Case = (&'static str, fn(&mut WriteTxn<'_>), fn(&mut WriteTxn<'_>));

const CASES: [Case; 7] = [
    (
        "delete",
        |txn| replace(txn, 150, &marked("a", 100)),
        |txn| assert!(txn.delete("values", &key(150)).unwrap()),
    ),
    (
        "replace with a shorter value",
        |txn| replace(txn, 151, &marked("b", 200)),
        |txn| replace(txn, 151, b"b"),
    ),
    (
        "replace with a longer value",
        |txn| replace(txn, 152, &marked("c", 40)),
        |txn| replace(txn, 152, &[b'c'; 300]),
    ),
    (
        "replace a value on more pages",
        |txn| replace(txn, 153, &marked("d", 9000)),
        |txn| replace(txn, 153, &[b'd'; 5000]),
    ),
    (
        "merge pages",
        |txn| {
            for n in 1000..1400 {
                let value = if n % 16 == 0 { vec![b'e'; 60] } else { marked("e", 60) };
                txn.put("values", &key(n), &value).unwrap();
            }
        },
        |txn| {
            for n in (1000..1400).filter(|n| n % 16 != 0) {
                assert!(txn.delete("values", &key(n)).unwrap());
            }
        },
    ),
    (
        "delete keys",
        |txn| {
            for n in 0..400 {
                txn.put("keys", &key(n), b"").unwrap();
                txn.put("keys", &marked_key(n), b"").unwrap();
            }
        },
        |txn| {
            for n in 0..400 {
                assert!(txn.delete("keys", &marked_key(n)).unwrap());
            }
        },
    ),
    (
        "delete the ids of a value",
        |txn| {
            txn.use_feature(Feature::CompactIndexes).unwrap();
            let mut other = [([&b"other\0"[..], &1_u64.to_be_bytes()].concat(), true)];
            txn.change_ids("ids", &mut other).unwrap();
            txn.change_ids("ids", &mut ids(true)).unwrap();
        },
        |txn| txn.change_ids("ids", &mut ids(false)).unwrap(),
    ),
];

fn new_store(path: &Path) -> Store {
    let store = Store::create(path).unwrap();
    change(&store, |txn| {
        for n in 0..300 {
            txn.put("values", &key(n), &[b'x'; 70]).unwrap();
        }
    });
    store
}

#[test]
fn removed_content_is_not_in_the_pages_in_use() {
    for (name, write, remove) in CASES {
        let dir = TestDir::new("unused");
        let store = new_store(&dir.join("a.lobster"));
        change(&store, write);
        let has_marked_page = || pages_in_use(&store).iter().any(|page| has_mark(&page.0));
        assert!(has_marked_page(), "{name}: the test writes no mark");
        assert!(has_mark(&copy(&store, &dir.join("b.lobster"))), "{name}");

        change(&store, remove);
        store.check().unwrap();
        assert!(!has_marked_page(), "{name}");
        assert!(!has_mark(&copy(&store, &dir.join("b.lobster"))), "{name}");
    }
}

/// The last commit is not complete, so the file opens with the one before it.
#[test]
fn a_stop_before_the_end_of_a_commit_changes_nothing() {
    for (name, write, remove) in CASES {
        let dir = TestDir::new("unused-stop");
        let path = dir.join("a.lobster");
        let store = new_store(&path);
        change(&store, write);
        let before = content(&store);
        change(&store, remove);
        let after = content(&store);
        let slot = store.lock_writer().meta.slot() as usize;
        drop(store);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[slot * PAGE_SIZE + 100] ^= 1;
        std::fs::write(&path, bytes).unwrap();

        let store = Store::open(&path).unwrap();
        store.check().unwrap();
        assert_eq!(content(&store), before, "{name}");
        assert!(has_mark(&copy(&store, &dir.join("b.lobster"))), "{name}");
        change(&store, remove);
        store.check().unwrap();
        assert_eq!(content(&store), after, "{name}");
        assert!(!has_mark(&copy(&store, &dir.join("b.lobster"))), "{name}");
    }
}

/// `LOBSTER_OLD_FILE` can name one more file of an earlier program, without a password.
#[test]
fn a_copy_of_an_old_file_has_no_unused_bytes() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lobster-core/tests/files");
    let mut files = vec![files.join("version-1.lobster"), files.join("release-0.1.0.lobster")];
    files.extend(std::env::var_os("LOBSTER_OLD_FILE").map(Into::into));
    for file in files {
        let dir = TestDir::new("unused-old");
        let path = dir.join("a.lobster");
        std::fs::copy(&file, &path).unwrap();
        let store = Store::open(&path).unwrap();
        let used = pages_in_use(&store);
        assert!(used.iter().any(|page| old_bytes(page) > 0), "{} tests nothing", file.display());
        // This also looks at each page of the copy.
        copy(&store, &dir.join("b.lobster"));
    }
}

/// The first change of a page of an old file also removes what was there before.
#[test]
fn a_changed_page_has_no_unused_bytes() {
    let mut page = Page::node(Kind::Leaf, Layout::Counted, 0);
    for n in 0..40 {
        assert!(page.insert_cell(n as usize, &leaf_cell(&key(n), &marked("", 48), None)));
    }
    for _ in 0..30 {
        page.remove_cell(3);
    }
    assert!(old_bytes(&page) > 0);
    let cells = |page: &Page| (0..page.count()).map(|i| page.cell(i).to_vec()).collect::<Vec<_>>();
    let (before, used) = (cells(&page), page.used());
    page.clear_unused();
    assert_eq!((cells(&page), page.used(), old_bytes(&page)), (before, used, 0));
    page.seal(7, 9);
    assert!(Page::from_disk(page.0, 7, 0).is_ok());

    // A chain page of a prepared file.
    let mut page = Page::chain(Kind::Overflow, b"short", 0);
    page.0[2000..2000 + MARK.len()].copy_from_slice(MARK);
    page.clear_unused();
    assert_eq!((page.payload(), old_bytes(&page)), (&b"short"[..], 0));
}

/// Two cells of a prepared page share bytes, and the sum of the lengths is still right.
#[test]
fn cells_that_share_bytes_do_not_stop_the_program() {
    let mut page = Page::node(Kind::Leaf, Layout::Plain, 0);
    page.insert_cell(0, &leaf_cell(b"a", &[1; 60], None));
    page.insert_cell(1, &leaf_cell(b"b", &[2; 60], None));
    page.insert_cell(2, &leaf_cell(b"c", &[3; 60], None));
    // The second slot now points into the value of the first cell, where another cell is.
    let inside = page.slot(0) + 7;
    let cell = leaf_cell(b"b", &[4; 53], None);
    page.0[inside..inside + cell.len()].copy_from_slice(&cell);
    let lost = page.cell_len(page.slot(1)) - cell.len();
    page.set_u16(HEADER + SLOT, inside as u16);
    page.set_u16(18, lost as u16);
    page.seal(5, 1);
    let mut page = Page::from_disk(page.0, 5, 0).unwrap();
    page.remove_cell(0);
    page.clear_unused();
    assert_eq!((page.key(0), page.key(1)), (&b"b"[..], &b"c"[..]));
    assert_eq!(old_bytes(&page), 0);
}
