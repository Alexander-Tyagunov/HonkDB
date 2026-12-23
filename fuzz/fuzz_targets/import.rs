//! Imports any bytes as a CSV, JSON or JSON lines file. The first byte selects the format.
#![no_main]

use std::path::PathBuf;
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Catalog, Database};
use lobster_import::{Plan, Source};
use lobster_store::Store;

static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    std::env::temp_dir().join(format!("lobster-fuzz-import-{}", std::process::id()))
});

fuzz_target!(|bytes: &[u8]| {
    std::fs::create_dir_all(&*DIR).unwrap();
    import(bytes);
    let _ = std::fs::remove_dir_all(&*DIR);
});

fn import(bytes: &[u8]) {
    let Some((format, content)) = bytes.split_first() else { return };
    let path = DIR.join(["file.csv", "file.json", "file.jsonl"][usize::from(format % 3)]);
    std::fs::write(&path, content).unwrap();
    let Ok(source) = Source::read(&path) else { return };
    let database = DIR.join("db.lobster");
    let _ = std::fs::remove_file(&database);
    let db = Database::create(&database).unwrap();
    let plan = Plan::new(&source, "rows", &Catalog::default());
    if plan.run(&db, &source, |_| true).is_ok() {
        drop(db);
        Store::open(&database).unwrap().check().unwrap();
    }
}
