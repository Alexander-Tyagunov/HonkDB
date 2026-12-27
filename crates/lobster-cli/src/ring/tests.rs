#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use super::file::{self, Entry, Of, Ring, find, load, save};
use super::keys::Keys;
use super::{join, tries};
use crate::test_dir::TestDir;

const PASSWORD: &str = "correct horse battery";

fn of(address: &str, name: Option<&str>) -> Of {
    Of {
        address: address.into(),
        name: name.map(Into::into),
        computer: "laptop".into(),
        certificate: Some("0102".into()),
    }
}

fn place(dir: &TestDir) -> PathBuf {
    dir.join("ring").join("keys")
}

/// A ring with the user `anna` at two servers.
fn make(path: &Path) -> (Ring, Vec<Keys>) {
    let (mut ring, opener) = Ring::new(PASSWORD).unwrap();
    let keys: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|address| {
            let keys = Keys::new().unwrap();
            let of = of(address, Some("anna"));
            ring.entries.push(Entry::new(of, &keys, &opener).unwrap());
            keys
        })
        .collect();
    save(path, None, &ring).unwrap();
    (ring, keys)
}

fn is_same(one: &Keys, two: &Keys) -> bool {
    one.token == two.token && one.public().unwrap().confirm_key == two.public().unwrap().confirm_key
}

fn change_text(path: &Path, change: impl FnOnce(&mut Json)) {
    let mut json: Json = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut json);
    fs::write(path, json.to_string()).unwrap();
}

#[test]
fn one_password_opens_the_keys_and_the_file_has_none_of_them() {
    let dir = TestDir::new("ring-open");
    let path = place(&dir);
    let (ring, keys) = make(&path);
    let opener = ring.open(&path, PASSWORD, true).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    for (entry, keys) in ring.entries.iter().zip(&keys) {
        assert!(is_same(&entry.keys(&opener).unwrap(), keys));
        for secret in [keys.token.as_str(), &keys.token[4..], &crate::token::hex(&*keys.confirm.0)]
        {
            assert!(!text.contains(secret));
        }
    }
    assert!(!text.contains(PASSWORD));
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);

    // A command that does not sign gets no key for signatures.
    let opener = ring.open(&path, PASSWORD, false).unwrap();
    assert_eq!(*ring.entries[0].token(&opener).unwrap(), *keys[0].token);
    assert!(ring.entries[0].confirm_key(&opener).is_err());
    assert!(Ring::new("short").is_err());
}

#[test]
fn a_new_ring_and_each_save_have_other_nonces() {
    let (dir, mut seen) = (TestDir::new("ring-nonces"), std::collections::HashSet::new());
    let path = place(&dir);
    let (mut ring, _) = make(&path);
    let opener = ring.open(&path, PASSWORD, true).unwrap();
    for _ in 0..50 {
        let of = ring.entries[0].of.clone();
        ring.entries[0].set_of(of, &opener).unwrap();
        let json = serde_json::to_value(&ring.entries[0]).unwrap();
        for kind in ["token", "confirm"] {
            assert!(seen.insert(json["keys"][kind]["nonce"].as_str().unwrap().to_owned()));
        }
    }
}

/// Somebody who can write the file cannot give a token to another server, or a server to another name.
#[test]
fn a_changed_entry_opens_nothing() {
    let dir = TestDir::new("ring-changed");
    let path = place(&dir);
    let (ring, _) = make(&path);
    let right = fs::read(&path).unwrap();
    let changes: [&dyn Fn(&mut Json); 8] = [
        &|ring| ring["entries"][0]["of"]["address"] = "c".into(),
        &|ring| ring["entries"][0]["of"]["name"] = "bo".into(),
        &|ring| ring["entries"][0]["of"]["computer"] = "phone".into(),
        &|ring| ring["entries"][0]["of"]["certificate"] = "0103".into(),
        &|ring| ring["entries"][0]["of"]["certificate"] = Json::Null,
        // The keys of the other server.
        &|ring| ring["entries"][0]["keys"] = ring["entries"][1]["keys"].clone(),
        // A token in the place of a key, and the other way.
        &|ring| {
            let token = ring["entries"][0]["keys"]["token"].clone();
            ring["entries"][0]["keys"]["token"] = ring["entries"][0]["keys"]["confirm"].clone();
            ring["entries"][0]["keys"]["confirm"] = token;
        },
        &|ring| ring["entries"][0]["keys"]["token"]["text"] = "00".into(),
    ];
    for (i, change) in changes.iter().enumerate() {
        fs::write(&path, &right).unwrap();
        change_text(&path, |json| change(json));
        let changed = load(&path).unwrap().unwrap();
        let opener = changed.open(&path, PASSWORD, true).unwrap();
        assert!(changed.entries[0].token(&opener).is_err(), "{i}");
        assert!(changed.entries[0].keys(&opener).is_err(), "{i}");
        assert!(ring.entries[0].keys(&opener).is_ok(), "{i}");
    }
    // A cheap work would make each guess cheap, and it opens nothing.
    fs::write(&path, &right).unwrap();
    change_text(&path, |json| json["work"]["passes"] = 1.into());
    assert!(load(&path).unwrap().unwrap().open(&path, PASSWORD, false).is_err());
}

#[test]
fn a_bad_file_is_an_error_and_never_a_new_ring() {
    let dir = TestDir::new("ring-bad");
    let path = place(&dir);
    assert!(load(&path).unwrap().is_none());
    assert!(find(&path, "a", None).unwrap().is_none());
    let (ring, _) = make(&path);
    let right = fs::read(&path).unwrap();
    let refused = |what: &str| {
        let error = format!("{:#}", load(&path).err().expect(what));
        assert!(error.contains(what), "{error}");
        let before = fs::read(&path).unwrap_or_default();
        assert!(save(&path, None, &Ring::new(PASSWORD).unwrap().0).is_err(), "{what}");
        assert_eq!(fs::read(&path).unwrap_or_default(), before, "{what}");
    };
    for wrong in [&right[..right.len() / 2], b"", b"{}"] {
        fs::write(&path, wrong).unwrap();
        refused("is damaged");
    }
    fs::write(&path, &right).unwrap();
    change_text(&path, |json| json["format"] = 2.into());
    refused("another version");
    fs::write(&path, &right).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    refused("chmod 600");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let folder = path.parent().unwrap();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o750)).unwrap();
    refused("chmod go-rwx");
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    let real = dir.join("real");
    fs::rename(&path, &real).unwrap();
    symlink(&real, &path).unwrap();
    refused("cannot open");
    fs::remove_file(&path).unwrap();
    fs::rename(&real, &path).unwrap();

    // Another command changed it in the meantime.
    let (other, _) = Ring::new(PASSWORD).unwrap();
    assert!(save(&path, None, &other).is_err());
    assert!(save(&path, Some(&other), &other).is_err());
    save(&path, Some(&ring), &other).unwrap();
}

#[test]
fn an_address_finds_its_user() {
    let dir = TestDir::new("ring-find");
    let path = place(&dir);
    let (mut ring, _) = make(&path);
    let old = ring.clone();
    let name = |address: &str, name: Option<&str>| {
        find(&path, address, name).map(|entry| entry.and_then(|entry| entry.of.name))
    };
    assert_eq!(name("a", None).unwrap().unwrap(), "anna");
    assert_eq!(name("a", Some("ANNA")).unwrap().unwrap(), "anna");
    assert!(name("c", None).unwrap().is_none());
    let error = name("a", Some("bo")).unwrap_err().to_string();
    assert!(error.contains("no 'bo' for a, only anna"), "{error}");

    let opener = ring.open(&path, PASSWORD, true).unwrap();
    let keys = join::prepare(&path, Some(&old), &ring, &opener, of("a", None)).unwrap();
    assert_eq!(name("a", None).unwrap().unwrap(), "anna", "one that did not finish is no user");
    join::prepare(&path, Some(&load(&path).unwrap().unwrap()), &ring, &opener, of("c", None))
        .unwrap();
    assert!(name("c", None).unwrap_err().to_string().contains("did not finish"));
    // The second try has the same keys, because the server can know them.
    ring = load(&path).unwrap().unwrap();
    let first = ring.entries[2].keys(&opener).unwrap();
    let mut again = of("c", None);
    again.certificate = Some("09".into());
    let second = join::prepare(&path, Some(&ring), &ring, &opener, again).unwrap();
    assert!(is_same(&first, &second) && !is_same(&first, &keys));

    let (old, mut two) = (load(&path).unwrap().unwrap(), old);
    let bo = Entry::new(of("a", Some("bo")), &Keys::new().unwrap(), &opener).unwrap();
    two.entries.push(bo);
    save(&path, Some(&old), &two).unwrap();
    let error = name("a", None).unwrap_err().to_string();
    assert!(error.contains("--login: anna, bo"), "{error}");
    assert_eq!(name("a", Some("bo")).unwrap().unwrap(), "bo");
}

#[test]
fn a_new_password_keeps_the_keys_and_says_that_they_are_old() {
    let dir = TestDir::new("ring-password");
    let path = place(&dir);
    let (mut ring, keys) = make(&path);
    let opener = ring.open(&path, PASSWORD, true).unwrap();
    let next = Keys::new().unwrap();
    ring.entries[1].set_next(Some(&next), &opener).unwrap();
    let (new, _) = ring.with_password(&opener, "another good password").unwrap();
    assert!(new.open(&path, PASSWORD, true).is_err());
    let opener = new.open(&path, "another good password", true).unwrap();
    for (entry, keys) in new.entries.iter().zip(&keys) {
        assert!(entry.needs_new && is_same(&entry.keys(&opener).unwrap(), keys));
    }
    assert!(is_same(&new.entries[1].next(&opener).unwrap().unwrap(), &next));
    assert!(new.entries[1].token(&opener).is_err(), "nobody knows which keys work");
}

#[test]
fn wrong_passwords_must_wait_together() {
    let dir = TestDir::new("ring-tries");
    let path = place(&dir);
    let (ring, _) = make(&path);
    for _ in 0..5 {
        let error = ring.open(&path, "wrong password", false).err().unwrap().to_string();
        assert!(error.contains("is wrong"), "{error}");
    }
    let error = ring.open(&path, PASSWORD, false).err().unwrap().to_string();
    assert!(error.contains("Try again in"), "also the right one: {error}");

    let path = dir.join("ring").join("other");
    let mut now = 1000;
    let waits: Vec<_> = (0..16)
        .map(|_| {
            let start = now;
            while tries::start_at(&path, now).is_err() {
                now += 1;
            }
            now - start
        })
        .collect();
    assert_eq!(waits, [0, 0, 0, 0, 0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
    assert!(tries::start_at(&path, now).is_err());
    tries::done(&path).unwrap();
    tries::start_at(&path, now).unwrap();
}

#[test]
fn the_place_is_in_the_folder_of_the_person() {
    assert!(file::place().unwrap().ends_with(".lobster/ring/keys"));
}
