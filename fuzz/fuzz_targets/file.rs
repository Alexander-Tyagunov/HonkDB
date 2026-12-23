//! Opens any bytes as a database, and reads, checks and changes it.
//!
//! A fuzz build does not compare checksums, because an attacker can compute them.
#![no_main]

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, QueryOptions, Value};
use lobster_store::{Direction, Store};

static PATH: LazyLock<PathBuf> = LazyLock::new(|| {
    std::env::temp_dir().join(format!("lobster-fuzz-file-{}", std::process::id()))
});

fuzz_target!(|bytes: &[u8]| {
    std::fs::write(&*PATH, bytes).unwrap();
    use_store();
    use_database();
    let _ = std::fs::remove_file(&*PATH);
});

fn use_store() -> Option<()> {
    let store = Store::open_with_cache(&*PATH, 64).ok()?;
    let _ = store.check();
    let read = store.read().ok()?;
    for direction in [Direction::Forward, Direction::Reverse] {
        if let Ok(tree) = read.tree("schema")
            && let Ok(mut range) = tree.range(&[], None, direction)
        {
            while let Ok(Some(entry)) = range.next_entry() {
                let _ = entry.value();
            }
        }
    }
    Some(())
}

fn use_database() -> Option<()> {
    let options = QueryOptions {
        max_rows: 1000,
        max_memory: 64 << 20,
        timeout: Some(Duration::from_secs(5)),
    };
    let db = Database::open(&*PATH).ok()?;
    let snapshot = db.read().ok()?;
    for collection in snapshot.catalog().collections.iter().take(4) {
        let name = &collection.name;
        for query in [
            name.clone(),
            format!("{name} | sort -id | take 5"),
            format!("{name} | agg n = count()"),
        ] {
            let _ = db.query(&query, &options).map(|result| result.into_json());
        }
        if let Ok(mut writer) = db.write() {
            let empty = vec![Value::Null; collection.fields.len()];
            let _ = writer.insert(name, None, &empty);
            let _ = writer.delete(name, 1);
            let _ = writer.commit();
        }
    }
    Some(())
}
