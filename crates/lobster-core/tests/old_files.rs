//! Opens the files that earlier versions wrote. Never replace a file in `tests/files`: add a new one
//! for each new version of the format.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::path::Path;

use lobster_core::{Database, QueryOptions};

/// The file has all page kinds: a long text needs overflow pages.
#[test]
fn a_file_of_format_1_opens_and_can_change() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/version-1.lobster");
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("version-1.lobster");
    let _ = fs::remove_file(&path);
    fs::copy(old, &path).unwrap();

    let db = Database::open(&path).unwrap();
    let query = |query: &str| {
        let rows = db.query(query, &QueryOptions::default()).unwrap().rows;
        rows.iter().map(|row| row[0].to_string()).collect::<Vec<_>>()
    };
    assert_eq!(query("customers | where city = \"Zagreb\" | select name"), ["Chloé Šimić"]);
    assert_eq!(query("customers | where since = \"2025-11-30\" | select weight"), ["0.0025"]);
    assert_eq!(
        query("orders | where total > 50 | sort total | select customer.name"),
        ["Chloé Šimić", "Ada Moreau"]
    );
    assert_eq!(query("orders | where paid | agg sum(total)"), ["95.15"]);
    assert_eq!(query("customers | where id = 2 | select note")[0].len(), 9_999);
    assert!(db.check().is_ok());

    db.change(|writer| writer.delete("orders", 1)).unwrap();
    drop(db);
    let db = Database::open(&path).unwrap();
    assert_eq!(db.query("orders", &QueryOptions::default()).unwrap().rows.len(), 2);
    fs::remove_file(path).unwrap();
}
