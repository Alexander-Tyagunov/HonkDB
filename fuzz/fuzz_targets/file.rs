//! Opens any bytes as a database, and reads, checks and changes it.
//!
//! A fuzz build does not compare checksums, because an attacker can compute them.
#![no_main]

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, QueryOptions, Type, Value};
use lobster_store::{Direction, ReadTxn, Store};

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
    let is_good = store.check().is_ok();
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
    for name in ["schema", "index/0/0", "index/0/1", "index/1/0", "index/1/1"] {
        let result = compare_counts(&read, name);
        assert!(!is_good || result.is_ok(), "{name}: {result:?}");
    }
    Some(())
}

/// Counts keys with the counts of the tree and with a scan. A checked file must give the same.
fn compare_counts(read: &ReadTxn, name: &str) -> lobster_store::Result<()> {
    let tree = read.tree(name)?;
    let mut keys = Vec::new();
    let mut range = tree.range(&[], None, Direction::Forward)?;
    while let Some(entry) = range.next_entry()?.filter(|_| keys.len() < 5000) {
        keys.push(entry.key().to_vec());
    }
    let mut same = true;
    for (n, key) in keys.iter().enumerate().step_by(1 + keys.len() / 10) {
        same &= tree.count(&[], Some(key))? == n as u64;
        same &= tree.key_at(n as u64)?.as_ref() == Some(key);
        same &= tree.has_key_in(key, None)? && tree.get(key)?.is_some();
    }
    if same { Ok(()) } else { Err(lobster_store::Error::Corrupt("wrong counts".into())) }
}

fn use_database() -> Option<()> {
    let options = QueryOptions {
        max_rows: 1000,
        max_memory: 64 << 20,
        timeout: Some(Duration::from_secs(5)),
        can_read_history: true,
        zone: None,
        ..QueryOptions::default()
    };
    let db = Database::open(&*PATH).ok()?;
    let snapshot = db.read().ok()?;
    for collection in snapshot.catalog().collections.iter().take(4) {
        let name = &collection.name;
        for query in [
            name.clone(),
            format!("{name} | sort -id | take 5"),
            format!("{name} | agg n = count()"),
            format!("{name} as of change 1"),
            format!("{name} as of now() - 1 | agg n = count()"),
        ] {
            let _ = db.query(&query, &options).map(|result| result.into_json());
        }
        let _ = db.query(&format!("{name} | skip 9 | take 5"), &options);
        for field in collection.fields.iter().filter(|field| field.indexed).take(3) {
            let field = &field.name;
            for query in [
                format!("{name} | group {field} | agg count()"),
                format!("{name} | where {field} != null | agg count()"),
                format!("{name} | sort {field} | skip 3 | take 5"),
                format!("{name} | sort -{field} | take 5"),
            ] {
                let _ = db.query(&query, &options);
            }
        }
        for field in collection.fields.iter().filter(|field| field.ty == Type::File).take(2) {
            for id in 1..4 {
                if let Ok(file) = snapshot.file(name, id, &field.name) {
                    let _ = snapshot.content(&file);
                }
            }
        }
        if let Ok(mut writer) = db.write() {
            let empty = vec![Value::Null; collection.fields.len()];
            let _ = writer.insert(name, None, &empty);
            let _ = writer.delete(name, 1);
            let _ = writer.update(name, 2, &[(0, Value::Null)]);
            let _ = writer.commit();
        }
    }
    Some(())
}
