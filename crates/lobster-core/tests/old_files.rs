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

#[test]
fn an_upgrade_keeps_the_old_file_and_all_content() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upgrade");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/version-1.lobster");
    let path = dir.join("shop.lobster");
    fs::copy(&original, &path).unwrap();
    let content = |path: &Path| {
        let db = Database::open(path).unwrap();
        assert!(db.check().is_ok());
        ["customers", "orders", "orders | where customer.city = \"Zagreb\" | select id"]
            .map(|query| db.query(query, &QueryOptions::default()).unwrap().into_json())
    };
    let before = content(&path);

    // The parts of an upgrade that lost its power do not stop the next one.
    fs::write(dir.join("shop.lobster.upgrade"), "part").unwrap();
    fs::write(dir.join("shop.lobster.upgrade.partial"), "part").unwrap();

    // Another user of the file stops the upgrade before it writes anything.
    let db = Database::open(&path).unwrap();
    assert!(db.is_old_format());
    assert!(Database::upgrade(&path).is_err());
    assert_eq!(fs::read(dir.join("shop.lobster.upgrade")).unwrap(), b"part");
    drop(db);

    let done = Database::upgrade(&path).unwrap();
    assert_eq!(fs::read(&done.old).unwrap(), fs::read(&original).unwrap());
    assert!(!Database::open(&path).unwrap().is_old_format());
    assert_eq!(content(&path), before);
    let mut names: Vec<_> =
        fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["shop.lobster", "shop.lobster.before-upgrade"]);

    // A second upgrade does not lose the first copy.
    let new = fs::read(&path).unwrap();
    let error = Database::upgrade(&path).unwrap_err().to_string();
    assert!(error.contains("before-upgrade exists already"), "{error}");
    assert!(fs::read(&path).unwrap() == new);
    assert_eq!(fs::read(&done.old).unwrap(), fs::read(&original).unwrap());
}

#[test]
fn a_damaged_file_does_not_upgrade() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upgrade-damaged");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/version-1.lobster");
    let mut bytes = fs::read(original).unwrap();
    let place = bytes.windows(6).rposition(|part| part == b"Zagreb").unwrap();
    bytes[place] ^= 1;
    let path = dir.join("shop.lobster");
    fs::write(&path, &bytes).unwrap();
    assert!(Database::upgrade(&path).unwrap_err().to_string().contains("checksum"));
    assert!(fs::read(&path).unwrap() == bytes);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}
