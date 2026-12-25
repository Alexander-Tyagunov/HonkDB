//! Changes an encrypted file in any way. Each record that is still readable must have its old value.
#![no_main]

#[path = "../../crates/test_dir.rs"]
mod test_dir;

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, Field, Secret, Type, Value};
use test_dir::TestDir;

const PAGE: usize = 4096;

struct Base {
    secret: Secret,
    bytes: Vec<u8>,
}

static BASE: LazyLock<Base> = LazyLock::new(|| {
    let dir = TestDir::new("fuzz-encrypted");
    let (path, file) = (dir.join("a.lobster"), dir.join("secret"));
    Secret::write_new_key(&file).unwrap();
    let secret = Secret::read_key(&file).unwrap();
    let db = Database::create_with_history_as(&path, Some(&secret)).unwrap();
    db.change(|writer| {
        writer.create_collection("a", vec![Field::new("n", Type::Int).indexed()])?;
        (1..=600).try_for_each(|n| writer.insert("a", None, &[Value::Int(n)]).map(drop))
    })
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&path).unwrap();
    Base { secret, bytes }
});

fuzz_target!(|bytes: &[u8]| {
    let base = &*BASE;
    let mut file = base.bytes.clone();
    // Each change has 6 bytes: what to do, a page, a place in it, a value.
    for change in bytes.chunks_exact(6).take(50) {
        let pages = file.len() / PAGE;
        if pages < 3 {
            break;
        }
        // The first pages have the envelopes and the meta pages, so they get more changes.
        let page = if change[0] & 128 == 0 { usize::from(change[1]) % 4 } else { change[1].into() };
        let page = page % pages * PAGE;
        let at = usize::from(u16::from_le_bytes([change[2], change[3]]));
        match change[0] % 5 {
            0 => file[page + at % PAGE] ^= change[4],
            1 => file.copy_within(at % pages * PAGE..(at % pages + 1) * PAGE, page),
            2 => file[page..page + PAGE].fill(change[4] & 1),
            3 => file.truncate(page + at % PAGE),
            _ => file.extend_from_slice(&base.bytes[..at % PAGE]),
        }
    }
    // One folder for each input, because a static value never goes away.
    let dir = TestDir::new("fuzz-encrypted");
    let path = dir.join("a.lobster");
    std::fs::write(&path, &file).unwrap();
    if let Ok(db) = Database::open_as(&path, Some(&base.secret), 1 << 20)
        && let Ok(snapshot) = db.read()
    {
        for id in [1, 300, 600] {
            if let Ok(Some(record)) = snapshot.get("a", id) {
                assert_eq!(record.value("n").unwrap(), Value::Int(id as i64));
            }
        }
        let _ = db.check();
        if let Ok(mut writer) = db.write() {
            let _ = writer.insert("a", None, &[Value::Int(0)]);
            let _ = writer.commit();
        }
    }
});
