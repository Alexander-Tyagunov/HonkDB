//! The file of the users, its commands, and two programs at one time.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::time::{Duration, Instant};

use honk_core::Database;
use honk_views::files::read;

use super::look::{Found, look_for};
use super::*;

mod people;

#[test]
fn a_token_works_until_its_last_day_or_until_someone_removes_it() {
    let dir = crate::test_dir::TestDir::new("tokens");
    let db = dir.join("a.honk");
    fs::write(&db, "").unwrap();
    let secret = add_app(&db, "site", Role::Write, None, Some(1)).unwrap();
    let old = add_app(&db, "old", Role::Admin, None, Some(1)).unwrap();
    assert!(add_app(&db, "site", Role::Read, None, None).is_err());
    assert!(add_app(&db, "a\"b", Role::Read, None, None).is_err());
    assert!(!fs::read_to_string(path(&db)).unwrap().contains(&secret["hnk_".len()..]));

    change(&db, |file| {
        file.users[1].last_day = Some(Date::today().days() - 1);
        Ok(())
    })
    .unwrap();
    let users = Users::of(&db);
    assert_eq!(users.find(&secret).unwrap().unwrap().role, Role::Write);
    assert!(users.find(&old).unwrap().is_none());
    assert!(users.find("").unwrap().is_none());

    run(Command::Remove { at: At::file(db.clone()), name: "site".into() }).unwrap();
    assert!(users.find(&secret).unwrap().is_none());
    fs::write(path(&db), "{").unwrap();
    assert!(users.find(&secret).is_err());
}

#[test]
fn a_new_token_tells_what_is_known_about_its_role() {
    let dir = crate::test_dir::TestDir::new("token-role");
    let path = dir.join("a.honk");
    let db = Database::create(&path).unwrap();
    db.change(|writer| {
        let name = honk_core::Field::new("name", honk_core::Type::String);
        writer.create_collection("items", vec![name])?;
        let (name, rule) = ("clerk".into(), "read items".into());
        writer.set_roles(vec![honk_core::Role { name, rule }])
    })
    .unwrap();
    let look = |role: &str| look_for(&path, role).unwrap();
    let open = look("clerk");
    assert!(matches!(open, Found::Unknown(_)));
    assert_eq!(open, look("other"));
    drop(db);
    assert_eq!((look("clerk"), look("other")), (Found::Works, Found::Missing));
    fs::write(&path, "this is no database").unwrap();
    let damaged = look("clerk");

    assert!(Found::Missing.note("other").contains("has no role 'other'"));
    let reasons = [(&open, "another program has"), (&damaged, "honk check")];
    for (found, reason) in reasons {
        let note = found.note("other");
        assert!(note.contains("was not checked, because"), "{note}");
        assert!(note.contains(reason), "{note}");
        assert_eq!(note.contains("another program"), *found == open, "{note}");
        assert!(!note.contains("encrypted"), "{note}");
    }
    for found in [Found::Missing, open, damaged] {
        let note = found.note("other");
        assert!(note.contains("The server refuses this user until the role exists"), "{note}");
    }
}

#[cfg(unix)]
#[test]
fn only_a_usual_file_can_be_the_lock_file() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, Instant};

    let dir = crate::test_dir::TestDir::new("lock");
    let db = dir.join("a.honk");
    fs::write(&db, "").unwrap();
    let place = with_suffix(&path(&db), ".lock");
    let refused = |kind: &str| {
        let start = Instant::now();
        let error = add_app(&db, "site", Role::Read, None, None).unwrap_err().to_string();
        assert!(error.contains(".users.lock is not a usual file"), "{kind}: {error}");
        // It does not wait for the other end of a pipe, and not for the lock.
        assert!(start.elapsed() < Duration::from_secs(5), "{kind}");
        assert!(!path(&db).exists(), "{kind}");
    };

    let other = dir.join("other");
    fs::write(&other, "text").unwrap();
    symlink(&other, &place).unwrap();
    refused("a link to a file");
    assert_eq!(fs::read_to_string(&other).unwrap(), "text");
    fs::remove_file(&place).unwrap();

    let missing = dir.join("missing");
    symlink(&missing, &place).unwrap();
    refused("a link to nothing");
    assert!(!missing.exists());
    fs::remove_file(&place).unwrap();

    let made = std::process::Command::new("mkfifo").arg(&place).status().unwrap();
    assert!(made.success());
    refused("a pipe");
    // With a reader, the system opens the pipe, and the look at the open file refuses it.
    let reader = rustix::fs::open(
        &place,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    )
    .unwrap();
    refused("a pipe with a reader");
    drop(reader);
    fs::remove_file(&place).unwrap();

    fs::create_dir(&place).unwrap();
    refused("a folder");
    fs::remove_dir(&place).unwrap();

    add_app(&db, "site", Role::Read, None, None).unwrap();
    assert!(fs::symlink_metadata(&place).unwrap().is_file());
}

#[test]
fn many_changes_at_one_time_are_all_saved_also_after_a_crash() {
    let dir = std::env::temp_dir().join(format!("honk-lock-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("a.honk");
    fs::write(&db, "").unwrap();
    // A program stopped in the middle of a change.
    fs::write(with_suffix(&path(&db), ".new"), "{").unwrap();
    fs::write(with_suffix(&path(&db), ".lock"), "").unwrap();
    std::thread::scope(|scope| {
        for i in 0..16 {
            let db = &db;
            scope.spawn(move || add_app(db, &format!("n{i}"), Role::Read, None, None).unwrap());
        }
    });
    assert_eq!(read::<UserFile>(&path(&db)).unwrap().users.len(), 16);
    assert!(!with_suffix(&path(&db), ".new").exists());
    fs::remove_dir_all(&dir).unwrap();
}

fn file() -> (crate::test_dir::TestDir, PathBuf) {
    let dir = crate::test_dir::TestDir::new("users");
    let db = dir.join("a.honk");
    fs::write(&db, "").unwrap();
    (dir, db)
}

fn rights(role: Role, knowledge: Knowledge) -> Rights {
    Rights { grant: Grant::All(role), knowledge }
}

#[test]
fn a_name_belongs_to_one_user_for_ever() {
    let (_dir, db) = file();
    let old = add_app(&db, "anna", Role::Read, None, Some(1)).unwrap();
    assert!(add_app(&db, "Anna", Role::Read, None, Some(1)).is_err(), "only the case is different");
    let id = Users::of(&db).find(&old).unwrap().unwrap().id;
    remove(&db, "ANNA").unwrap();
    let error = add_app(&db, "anna", Role::Read, None, Some(1)).unwrap_err().to_string();
    assert!(error.contains("--again"), "{error}");
    let again = |name| {
        let rights = rights(Role::Read, Knowledge::None);
        New { name, is_person: false, rights, days: None, again: true }
    };
    let new = add(&db, again("anna")).unwrap();
    let users = Users::of(&db);
    assert!(users.find(&old).unwrap().is_none());
    assert_ne!(users.find(&new).unwrap().unwrap().id, id);
    assert!(add(&db, again("anna")).is_err(), "it is there now");
}

#[test]
fn a_change_acts_at_once_and_keeps_the_id() {
    let (_dir, db) = file();
    let secret = add_app(&db, "site", Role::Write, None, None).unwrap();
    let users = Users::of(&db);
    let before = users.find(&secret).unwrap().unwrap();
    assert_eq!(before.sight().notes, NoteRight::None, "nobody gave the right");
    set_rights(&db, "site", rights(Role::Write, Knowledge::Add)).unwrap();
    assert!(!users.has(&before).unwrap(), "a long request with the old rights ends");
    let after = users.find(&secret).unwrap().unwrap();
    assert_eq!((after.sight().notes, &after.id), (NoteRight::Write, &before.id));
    let new = renew(&db, "site").unwrap();
    assert!(users.find(&secret).unwrap().is_none() && !users.has(&after).unwrap());
    assert_eq!(users.find(&new).unwrap().unwrap().id, before.id);
}

#[test]
fn some_rights_do_not_go_together() {
    let (_dir, db) = file();
    let secret = add_app(&db, "site", Role::Read, None, None).unwrap();
    for wrong in [
        rights(Role::Read, Knowledge::Add),
        rights(Role::Backup, Knowledge::Use),
        // It has no end.
        rights(Role::Admin, Knowledge::None),
        Rights { grant: Grant::Some("sales".into()), knowledge: Knowledge::Use },
    ] {
        assert!(set_rights(&db, "site", wrong.clone()).is_err(), "{wrong:?}");
    }
    assert!(add_app(&db, "root", Role::Admin, None, None).is_err());
    let user = Users::of(&db).find(&secret).unwrap().unwrap();
    assert_eq!((user.role, user.only), (Role::Read, None));
}

#[test]
fn each_role_permits_only_its_part() {
    use Role::*;
    let all = [Read, Write, Admin, Backup];
    let can = |role: Role| all.map(|needed| role.permits(needed));
    assert_eq!(can(Read), [true, false, false, false]);
    assert_eq!(can(Write), [true, true, false, false]);
    assert_eq!(can(Admin), [true; 4]);
    assert_eq!(can(Backup), [false, false, false, true]);
}

#[test]
fn a_file_with_two_meanings_refuses_all() {
    let (_dir, db) = file();
    let secret = add_app(&db, "a", Role::Read, None, None).unwrap();
    add_app(&db, "b", Role::Read, None, None).unwrap();
    let good: serde_json::Value = serde_json::from_slice(&fs::read(path(&db)).unwrap()).unwrap();
    let users = Users::of(&db);
    type Change = fn(&mut serde_json::Value);
    let changes: [(&str, Change); 8] = [
        ("an access and a role", |file| file["users"][1]["role"] = "sales".into()),
        ("no access", |file| drop(file["users"][1].as_object_mut().unwrap().remove("access"))),
        ("a name twice", |file| file["users"][1]["name"] = "A".into()),
        ("an id twice", |file| file["users"][1]["id"] = file["users"][0]["id"].clone()),
        ("a key twice", |file| file["users"][1]["keys"] = file["users"][0]["keys"].clone()),
        ("a new format", |file| file["format"] = 2.into()),
        ("a new member", |file| file["users"][1]["groups"] = "all".into()),
        ("a new access", |file| file["users"][1]["access"] = "owner".into()),
    ];
    for (what, change) in changes {
        let mut file = good.clone();
        change(&mut file);
        fs::write(path(&db), file.to_string()).unwrap();
        assert!(users.find(&secret).is_err(), "{what}");
        assert!(remove(&db, "b").is_err(), "{what}: no command makes it worse");
        fs::write(path(&db), good.to_string()).unwrap();
        assert!(users.find(&secret).unwrap().is_some(), "{what}");
    }
    fs::remove_file(path(&db)).unwrap();
    assert!(users.find(&secret).unwrap().is_none());
}

/// Two changes in one tick of the clock can give files of one size and one time.
#[test]
fn a_key_ends_also_when_size_and_time_stay_equal() {
    let (_dir, db) = file();
    let secret = add_app(&db, "a", Role::Read, None, None).unwrap();
    let users = Users::of(&db);
    assert!(users.find(&secret).unwrap().is_some());
    let old = fs::metadata(path(&db)).unwrap();
    let mut file: serde_json::Value =
        serde_json::from_slice(&fs::read(path(&db)).unwrap()).unwrap();
    file["users"][0]["keys"][0]["sha256"] = hash("another key").into();
    let other = path(&db).with_extension("other");
    fs::write(&other, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(old.modified().unwrap())
        .unwrap();
    fs::rename(&other, path(&db)).unwrap();
    let new = fs::metadata(path(&db)).unwrap();
    assert_eq!((new.len(), new.modified().unwrap()), (old.len(), old.modified().unwrap()));
    assert!(users.find(&secret).unwrap().is_none());
}

#[test]
fn the_file_gets_the_day_of_the_last_use() {
    let (_dir, db) = file();
    let secret = add_app(&db, "a", Role::Read, None, None).unwrap();
    let users = Users::of(&db);
    let user = users.find(&secret).unwrap().unwrap();
    assert!(!users.note_day(&user, Instant::now()));
    change(&db, |file| {
        file.users[0].keys[0].used -= 3;
        Ok(())
    })
    .unwrap();
    let now = Instant::now();
    assert!(users.note_day(&user, now));
    assert!(!users.note_day(&user, now), "one thread is enough");
    // A file that nobody can write stops only this work, and the next try comes a minute later.
    let new = with_suffix(&path(&db), ".new");
    fs::create_dir(&new).unwrap();
    assert!(users.save_days().is_err());
    assert!(!users.note_day(&user, now));
    let later = Instant::now() + Duration::from_secs(61);
    assert!(users.note_day(&user, later));
    fs::remove_dir(&new).unwrap();
    users.save_days().unwrap();
    assert!(!users.note_day(&user, later));
    assert_eq!(load(&path(&db)).unwrap().users[0].keys[0].used, today());
    assert!(users.has(&user).unwrap(), "the day changes no right");
}

#[test]
fn a_role_with_a_user_stays() {
    let (_dir, db) = file();
    add_app(&db, "anna", Role::Write, Some("sales"), None).unwrap();
    assert!(check_unused(&db, "sales").unwrap_err().to_string().contains("anna"));
    check_unused(&db, "other").unwrap();
    remove(&db, "anna").unwrap();
    check_unused(&db, "sales").unwrap();
}
