//! Stops a change after each of its writes.

use std::fs;
use std::io;
use std::sync::{Arc, Mutex};

use lobster_core::Database;
use lobster_store::Storage;

use super::common::TestDb;

/// The bytes of the file, and each write with its offset.
type Writes = (Vec<u8>, Vec<(u64, Vec<u8>)>);

/// Keeps all writes, so the test can stop after each of them.
#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Writes>>);

fn put(bytes: &mut Vec<u8>, buf: &[u8], offset: u64) {
    let (start, end) = (offset as usize, offset as usize + buf.len());
    if bytes.len() < end {
        bytes.resize(end, 0);
    }
    bytes[start..end].copy_from_slice(buf);
}

impl Storage for Journal {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.lock().unwrap().0.len() as u64)
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let (state, start) = (self.0.lock().unwrap(), offset as usize);
        let part = state.0.get(start..start + buf.len()).ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(part);
        Ok(())
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        put(&mut state.0, buf, offset);
        state.1.push((offset, buf.to_vec()));
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs `change` after `start`, and opens the file as it was after each write of the change. `is_new`
/// looks at it, and tells if the change is there. First it must be missing, and then there.
pub fn crash(
    name: &str,
    start: impl FnOnce(&Database),
    change: impl FnOnce(&Database),
    is_new: impl Fn(&Database) -> bool,
) {
    let journal = Journal::default();
    let db = Database::create_in(Box::new(journal.clone())).unwrap();
    start(&db);
    let mut bytes = {
        let mut state = journal.0.lock().unwrap();
        state.1.clear();
        state.0.clone()
    };
    change(&db);
    let writes = std::mem::take(&mut journal.0.lock().unwrap().1);
    assert!(writes.len() > 1);

    let test = TestDb::new(name);
    let mut found = Vec::new();
    for step in 0..=writes.len() {
        if step > 0 {
            let (offset, buf) = &writes[step - 1];
            put(&mut bytes, buf, *offset);
        }
        let path = test.path(&format!("{step}.lobster"));
        fs::write(&path, &bytes).unwrap();
        let db = Database::open(&path).unwrap();
        db.check().unwrap();
        found.push(is_new(&db));
        drop(db);
        fs::remove_file(&path).unwrap();
    }
    assert_eq!((found[0], found[found.len() - 1]), (false, true));
    assert!(found.is_sorted(), "{found:?}");
}
