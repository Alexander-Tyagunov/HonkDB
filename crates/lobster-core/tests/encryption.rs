//! Encrypted database files.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::path::{Path, PathBuf};

use lobster_core::{Database, Error, Field, QueryOptions, Secret, StoreError, Type, Value};

const CACHE: usize = 1 << 20;

fn directory(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("encryption-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    dir
}

fn new_key(dir: &Path, name: &str) -> Secret {
    let path = dir.join(name);
    Secret::write_new_key(&path).unwrap();
    Secret::read_key(&path).unwrap()
}

fn fill(db: &Database) {
    db.change(|writer| {
        let name = Field::new("name", Type::String).indexed();
        writer.create_collection("clients", vec![name])?;
        for i in 0..600 {
            writer.insert("clients", None, &[Value::Str(format!("Known Text {i}").into())])?;
        }
        // A long text needs overflow pages. Its field has no index.
        writer.create_collection("notes", vec![Field::new("text", Type::String)])?;
        writer.insert("notes", None, &[Value::Str("Known Text ".repeat(3000).into())])
    })
    .unwrap();
}

/// Looks for the text of a record and for the name of a collection in all files of the directory.
fn has_known_text(dir: &Path) -> bool {
    let has = |text: &[u8], part: &[u8]| text.windows(part.len()).any(|bytes| bytes == part);
    fs::read_dir(dir).unwrap().any(|entry| {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        has(&bytes, b"Known Text") || has(&bytes, b"clients")
    })
}

fn count(db: &Database) -> u64 {
    assert!(db.is_encrypted());
    db.check().unwrap();
    let rows = db.query("clients | agg count()", &QueryOptions::default()).unwrap().rows;
    rows[0][0].to_string().parse().unwrap()
}

#[test]
fn copies_and_upgrades_stay_encrypted() {
    let dir = directory("copies");
    let path = dir.join("a.lobster");
    let secret = new_key(&dir, "key");
    let db = Database::create_with_history_as(&path, Some(&secret)).unwrap();
    fill(&db);
    assert_eq!(count(&db), 600);
    db.backup(dir.join("backup.lobster")).unwrap();
    drop(db);
    Database::upgrade_as(&path, Some(&secret)).unwrap();
    assert!(!has_known_text(&dir));
    for name in ["a.lobster", "backup.lobster", "a.lobster.before-upgrade"] {
        let db = Database::open_as(dir.join(name), Some(&secret), CACHE).unwrap();
        assert_eq!(count(&db), 600);
    }
}

#[test]
fn only_the_right_secret_opens_the_file() {
    let dir = directory("secrets");
    let path = dir.join("a.lobster");
    let password = Secret::new_password("correct horse battery staple").unwrap();
    fill(&Database::create_as(&path, Some(&password)).unwrap());

    let open = |secret: Option<&Secret>| match Database::open_as(&path, secret, CACHE) {
        Ok(db) => Ok(count(&db)),
        Err(Error::Store(error)) => Err(error),
        Err(error) => panic!("{error}"),
    };
    let before = fs::read(&path).unwrap();
    let key = new_key(&dir, "key");
    assert!(matches!(open(None), Err(StoreError::Encrypted)));
    assert!(matches!(open(Some(&Secret::password("wrong"))), Err(StoreError::WrongKey)));
    assert!(matches!(open(Some(&key)), Err(StoreError::WrongKey)));
    // A program that cannot open the file does not change it.
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(open(Some(&password)).unwrap(), 600);

    assert!(Database::change_secret(&path, &key, &password).is_err());
    Database::change_secret(&path, &password, &key).unwrap();
    assert!(matches!(open(Some(&password)), Err(StoreError::WrongKey)));
    assert_eq!(open(Some(&key)).unwrap(), 600);
}

#[test]
fn a_database_can_get_and_lose_its_encryption() {
    let dir = directory("protect");
    let path = dir.join("a.lobster");
    let keep = dir.join("a.lobster.before-upgrade");
    let secret = new_key(&dir, "key");
    fill(&Database::create(&path).unwrap());
    assert!(has_known_text(&dir));

    // A key for a file without encryption is an error: somebody can have replaced the file.
    let open = |secret: Option<&Secret>| Database::open_as(&path, secret, CACHE);
    assert!(matches!(open(Some(&secret)), Err(Error::Store(StoreError::NotEncrypted))));

    Database::protect(&path, None, Some(&secret)).unwrap();
    fs::remove_file(&keep).unwrap();
    assert!(!has_known_text(&dir));
    assert_eq!(count(&open(Some(&secret)).unwrap()), 600);

    // A new data key: the pages of the earlier file do not fit into the new one.
    let other = new_key(&dir, "other");
    Database::protect(&path, Some(&secret), Some(&other)).unwrap();
    let (new, old) = (fs::read(&path).unwrap(), fs::read(&keep).unwrap());
    let mixed = [&new[..4 * 4096], &old[4 * 4096..]].concat();
    fs::write(dir.join("mixed.lobster"), mixed).unwrap();
    let mixed = Database::open_as(dir.join("mixed.lobster"), Some(&other), CACHE);
    assert!(mixed.and_then(|db| db.check()).is_err());
    fs::remove_file(&keep).unwrap();

    Database::protect(&path, Some(&other), None).unwrap();
    let db = open(None).unwrap();
    assert!(!db.is_encrypted());
    db.check().unwrap();
}

#[test]
fn secrets_from_a_person_are_checked() {
    let dir = directory("input");
    assert!(Secret::new_password("short").is_err());
    let path = dir.join("key");
    Secret::write_new_key(&path).unwrap();
    assert!(Secret::write_new_key(&path).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    for text in ["", "0123", &"x".repeat(64), &"0".repeat(65), &"é".repeat(32)] {
        fs::write(&path, text).unwrap();
        assert!(Secret::read_key(&path).is_err(), "{text}");
    }
    assert_eq!(format!("{:?}", Secret::password("known")), "Secret");
}

#[test]
fn damage_does_not_look_like_a_file_without_encryption() {
    let dir = directory("damage");
    let path = dir.join("a.lobster");
    let secret = new_key(&dir, "key");
    fill(&Database::create_as(&path, Some(&secret)).unwrap());
    let good = fs::read(&path).unwrap();
    let open = || match Database::open_as(&path, Some(&secret), CACHE) {
        Err(Error::Store(error)) => error,
        other => panic!("{:?}", other.map(|_| ())),
    };
    let mut bytes = good.clone();
    bytes[100] ^= 1;
    bytes[4096 + 100] ^= 1;
    fs::write(&path, bytes).unwrap();
    assert!(matches!(open(), StoreError::Corrupt(_)));
    fs::write(&path, &good[..1000]).unwrap();
    assert!(matches!(open(), StoreError::Corrupt(_)));
}

#[test]
fn a_file_that_does_not_open_keeps_its_secret() {
    let dir = directory("keeps");
    let path = dir.join("a.lobster");
    let [old, new] = ["old", "new"].map(|name| new_key(&dir, name));
    fill(&Database::create_as(&path, Some(&old)).unwrap());
    let mut bytes = fs::read(&path).unwrap();
    // Both meta pages of the engine come after the two envelopes.
    for page in [2, 3] {
        bytes[page * 4096 + 50] ^= 1;
    }
    fs::write(&path, &bytes).unwrap();
    assert!(Database::change_secret(&path, &old, &new).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn a_file_without_encryption_is_only_for_its_owner() {
    use std::os::unix::fs::PermissionsExt;

    let dir = directory("rights");
    let path = dir.join("a.lobster");
    let secret = new_key(&dir, "key");
    fill(&Database::create_as(&path, Some(&secret)).unwrap());
    let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    Database::upgrade_as(&path, Some(&secret)).unwrap();
    assert_eq!(mode(), 0o644);
    fs::remove_file(dir.join("a.lobster.before-upgrade")).unwrap();
    Database::protect(&path, Some(&secret), None).unwrap();
    assert_eq!(mode(), 0o600);
}
