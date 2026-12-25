#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[allow(dead_code, reason = "these tests need only random numbers")]
#[path = "../../../lobster-store/tests/common/mod.rs"]
mod common;
#[allow(dead_code, reason = "these tests do not need all of it")]
#[path = "../../../lobster-store/tests/common/disk.rs"]
mod disk;

use common::Rng;
use disk::{Disk, Step, cut, write};
use lobster_store::Store;
use serde_json::json;

use super::*;
use crate::{Field, QueryOptions, Type};

const MINUTE: i64 = 60_000_000;

fn at(minutes: i64) -> Timestamp {
    Timestamp::from_micros((1_000_000 + minutes) * MINUTE).unwrap()
}

fn key(client: u8, key: u8) -> RequestKey {
    RequestKey { client: [client; 16], key: [key; 16], request: [key; 32] }
}

fn database(disk: &Disk) -> Database {
    let db = Database::create_in(Box::new(disk.clone())).unwrap();
    db.change(|w| w.create_collection("items", vec![Field::new("name", Type::String)])).unwrap();
    db
}

fn open(disk: &Disk) -> Database {
    Database::new(Store::open_in(Box::new(disk.clone()), 64).unwrap())
}

/// What a program does for a write with a key. The second value is `false` when there is no place.
fn save(db: &Database, key: RequestKey, now: Timestamp) -> Result<(Known, bool)> {
    db.change(move |writer| {
        let known = writer.known(&key, now)?;
        if known != Known::New {
            return Ok((known, true));
        }
        if !writer.has_place_for_answer(&key, now)? {
            return Ok((known, false));
        }
        let mut answer = SavedAnswer { inserted: 1, ..SavedAnswer::default() };
        let record = json!({ "name": format!("{:?}", key.key) });
        let id = writer.insert_json("items", record.as_object().unwrap())?;
        writer.add_to_answer(&mut answer, "items", id)?;
        writer.keep_answer(&key, now, answer)?;
        Ok((known, true))
    })
}

/// Moves the clock that cannot jump. The other one is the parameter `now` of each call.
fn pass(db: &Database, minutes: u64) {
    db.ages.skip(Duration::from_secs(60 * minutes));
}

fn count(db: &Database) -> u64 {
    let snapshot = db.read().unwrap();
    snapshot.count(snapshot.catalog().collection("items").unwrap()).unwrap()
}

fn answers(db: &Database) -> u64 {
    db.check().unwrap();
    db.read().unwrap().tree(ANSWERS_TREE).unwrap().len()
}

#[test]
fn a_key_belongs_to_one_client_and_one_request() {
    let db = database(&Disk::default());
    assert_eq!(save(&db, key(1, 1), at(0)).unwrap(), (Known::New, true));
    let (Known::Saved(answer), true) = save(&db, key(1, 1), at(1)).unwrap() else { panic!() };
    assert_eq!((answer.ids(), answer.inserted), (vec![1], 1));

    let other = RequestKey { request: [9; 32], ..key(1, 1) };
    assert_eq!(save(&db, other, at(1)).unwrap().0, Known::OtherRequest);
    // Another client learns nothing about the key, and can use it.
    assert_eq!(db.read().unwrap().known(&key(2, 1), at(1)).unwrap(), Known::New);
    assert_eq!(save(&db, key(2, 1), at(1)).unwrap().0, Known::New);
    assert_eq!((count(&db), answers(&db)), (2, 2));
}

#[test]
fn only_old_answers_go_away() {
    let db = database(&Disk::default());
    for i in 0..20 {
        assert_eq!(save(&db, key(1, i), at(i.into())).unwrap(), (Known::New, true));
    }
    // This client has its limit. Another one does not notice that.
    assert_eq!(save(&db, key(1, 20), at(69)).unwrap(), (Known::New, false));
    assert_eq!(save(&db, key(2, 20), at(69)).unwrap(), (Known::New, true));
    assert_eq!((count(&db), answers(&db)), (21, 21));
    assert!(matches!(save(&db, key(1, 0), at(69)).unwrap().0, Known::Saved(_)));

    // The first answer is too old now, so there is one place.
    pass(&db, 72);
    assert_eq!(save(&db, key(1, 20), at(71)).unwrap(), (Known::New, true));
    assert_eq!(answers(&db), 21);
    assert!(matches!(save(&db, key(1, 1), at(71)).unwrap().0, Known::Saved(_)));

    // The answers of clients that never come back go away too, a few with each write.
    pass(&db, 72);
    for i in 0..4 {
        let before = answers(&db);
        assert_eq!(save(&db, key(3, i), at(500)).unwrap(), (Known::New, true));
        assert!(answers(&db) + 7 >= before);
    }
    assert_eq!(answers(&db), 4);
}

#[test]
fn an_old_key_can_start_again() {
    let db = database(&Disk::default());
    // One write removes 8 of them. The answer of the last key is still there then.
    for i in 0..12 {
        save(&db, key(1, i), at(i.into())).unwrap();
    }
    pass(&db, 72);
    assert_eq!(save(&db, key(1, 11), at(200)).unwrap(), (Known::New, true));
    assert!(matches!(save(&db, key(1, 11), at(201)).unwrap().0, Known::Saved(_)));
    assert_eq!((count(&db), answers(&db)), (13, 4));
}

/// The clock of the computer jumps, and a client then repeats its write.
#[test]
fn a_clock_that_jumps_ends_no_key() {
    let is_saved = |db: &Database, key: RequestKey, now: i64| {
        let known = db.read().unwrap().known(&key, at(now)).unwrap();
        assert_eq!(db.write().unwrap().known(&key, at(now)).unwrap(), known);
        matches!(known, Known::Saved(_))
    };
    let disk = Disk::default();
    let db = database(&disk);
    save(&db, key(1, 1), at(0)).unwrap();
    // All of these answers are younger than 7 days.
    for now in [71, 5_000, -5_000] {
        assert!(matches!(save(&db, key(1, 1), at(now)).unwrap().0, Known::Saved(_)), "{now}");
        // A new write must not remove it either. Its own time can be a wrong one.
        assert_eq!(save(&db, key(now as u8, 2), at(now)).unwrap(), (Known::New, true));
        assert!(is_saved(&db, key(1, 1), 5_000) && is_saved(&db, key(now as u8, 2), 5_000));
    }
    assert_eq!((count(&db), answers(&db)), (4, 4));

    // After a start, nobody knows the age of the answers in the file.
    drop(db);
    let db = open(&disk);
    pass(&db, 69);
    assert!(is_saved(&db, key(1, 1), 5_000));
    save(&db, key(1, 3), at(50)).unwrap();
    pass(&db, 3);
    // Now this program ran for more than 70 minutes, and only the last answer is younger.
    assert!(!is_saved(&db, key(1, 1), 5_000) && is_saved(&db, key(1, 3), 5_000));
    // By the clock of the computer, it is not old yet.
    assert!(is_saved(&db, key(1, 1), 60));
    assert_eq!(save(&db, key(1, 1), at(5_000)).unwrap(), (Known::New, true));
}

/// The clock of a computer without a battery can jump by years while the program runs.
#[test]
fn a_large_jump_ends_no_key_of_this_run() {
    const JUMP: i64 = 8 * 24 * 60;
    let disk = Disk::default();
    let db = database(&disk);
    save(&db, key(1, 1), at(0)).unwrap();
    drop(db);
    let db = open(&disk);
    save(&db, key(1, 2), at(1)).unwrap();
    // Another client also looks for old answers when it writes.
    assert_eq!(save(&db, key(2, 1), at(JUMP)).unwrap(), (Known::New, true));
    for minutes in [0, 69] {
        pass(&db, minutes);
        assert!(matches!(save(&db, key(1, 2), at(JUMP + 69)).unwrap().0, Known::Saved(_)));
    }
    assert_eq!(count(&db), 3);
    pass(&db, 3);
    assert_eq!(save(&db, key(1, 2), at(JUMP + 72)).unwrap(), (Known::New, true));
}

/// A program that never runs for 70 minutes also removes old answers.
#[test]
fn a_short_program_removes_answers_after_a_week() {
    const DAY: i64 = 24 * 60;
    let disk = Disk::default();
    let db = database(&disk);
    // This client has its limit.
    for i in 0..20 {
        save(&db, key(1, i), at(0)).unwrap();
    }
    drop(db);
    let db = open(&disk);
    assert!(matches!(save(&db, key(1, 1), at(6 * DAY)).unwrap().0, Known::Saved(_)));
    assert_eq!(save(&db, key(1, 20), at(6 * DAY)).unwrap(), (Known::New, false));
    drop(db);
    let db = open(&disk);
    assert_eq!(db.read().unwrap().known(&key(1, 1), at(8 * DAY)).unwrap(), Known::New);
    assert_eq!(save(&db, key(1, 20), at(8 * DAY)).unwrap(), (Known::New, true));
    // One write removes 8 of them.
    assert_eq!((count(&db), answers(&db)), (21, 13));
}

#[test]
fn a_change_that_fails_uses_no_key() {
    let db = database(&Disk::default());
    let failed = db.change(|writer| {
        writer.keep_answer(&key(1, 1), at(0), SavedAnswer::default())?;
        writer.insert_json("items", json!({ "wrong": 1 }).as_object().unwrap())
    });
    assert!(failed.is_err());
    assert_eq!(save(&db, key(1, 1), at(0)).unwrap().0, Known::New);
}

#[test]
fn two_writes_at_the_same_time_run_once() {
    let db = database(&Disk::default());
    for i in 0..20 {
        let results = std::thread::scope(|scope| {
            let tries = [0; 8].map(|_| scope.spawn(|| save(&db, key(i, 1), at(0)).unwrap().0));
            tries.map(|one| one.join().unwrap())
        });
        assert_eq!(results.iter().filter(|known| **known == Known::New).count(), 1);
        assert_eq!(count(&db), u64::from(i) + 1);
    }
}

#[test]
fn a_purge_leaves_no_id_in_an_answer() {
    let db = database(&Disk::default());
    db.change(|writer| {
        let mut answer = SavedAnswer::default();
        for _ in 0..4 {
            let id = writer.insert_json("items", &serde_json::Map::new())?;
            writer.add_to_answer(&mut answer, "items", id)?;
        }
        assert_eq!(answer.ids.len(), 1);
        writer.keep_answer(&key(1, 1), at(0), answer)
    })
    .unwrap();
    let ids = || match db.read().unwrap().known(&key(1, 1), at(0)).unwrap() {
        Known::Saved(answer) => answer.ids(),
        other => panic!("{other:?}"),
    };
    assert_eq!(ids(), [1, 2, 3, 4]);
    // The other ids keep their places.
    for (id, left) in [(2, [1, 0, 3, 4]), (4, [1, 0, 3, 0]), (1, [0, 0, 3, 0]), (3, [0; 4])] {
        db.change(move |writer| writer.purge("items", id)).unwrap();
        assert_eq!(ids(), left);
        assert_eq!(answers(&db), 1);
    }
}

/// A purge changes the answers in parts. One part has only a few answers here.
#[test]
fn a_purge_finds_its_id_in_many_answers() {
    const CLIENTS: u8 = 60;
    let db = database(&Disk::default());
    db.change(|writer| writer.insert_json("items", &serde_json::Map::new())).unwrap();
    db.change(|writer| {
        for client in 0..CLIENTS {
            let mut answer = SavedAnswer::default();
            // Each third answer does not have the record.
            if client % 3 > 0 {
                writer.add_to_answer(&mut answer, "items", 1)?;
            }
            let id = writer.insert_json("items", &serde_json::Map::new())?;
            writer.add_to_answer(&mut answer, "items", id)?;
            writer.keep_answer(&key(client, 1), at(0), answer)?;
        }
        Ok(())
    })
    .unwrap();
    db.change(|writer| writer.purge("items", 1)).unwrap();
    assert_eq!(answers(&db), u64::from(CLIENTS));
    for client in 0..CLIENTS {
        let known = db.read().unwrap().known(&key(client, 1), at(0)).unwrap();
        let Known::Saved(answer) = known else { panic!("{known:?}") };
        let own = u64::from(client) + 2;
        let expected = if client % 3 > 0 { vec![0, own] } else { vec![own] };
        assert_eq!(answer.ids(), expected, "{client}");
    }
}

/// The answer is in the file after the purge, and it must not have the id either.
#[test]
fn a_change_can_purge_its_own_new_records() {
    let db = database(&Disk::default());
    db.change(|writer| {
        let mut answer = SavedAnswer::default();
        for _ in 0..5 {
            let id = writer.insert_json("items", &serde_json::Map::new())?;
            writer.add_to_answer(&mut answer, "items", id)?;
        }
        for id in [2, 3, 5] {
            writer.purge("items", id)?;
        }
        writer.keep_answer(&key(1, 1), at(0), answer)
    })
    .unwrap();
    let known = db.read().unwrap().known(&key(1, 1), at(0)).unwrap();
    let Known::Saved(answer) = known else { panic!("{known:?}") };
    assert_eq!(answer.ids(), [1, 0, 0, 4, 0]);
    assert_eq!(answer.ids.len(), 4);
    assert_eq!((count(&db), answers(&db)), (2, 1));
}

/// A time without its answer is damage. It must not stop the removal of the others.
#[test]
fn a_time_without_an_answer_goes_away() {
    let db = database(&Disk::default());
    let mut writer = db.write().unwrap();
    writer.txn.use_feature(Feature::SavedAnswers).unwrap();
    for i in 0..9 {
        writer.txn.put(TIMES_TREE, &key(1, i).time(5), &[]).unwrap();
    }
    writer.commit().unwrap();
    pass(&db, 72);
    for i in 20..22 {
        save(&db, key(1, i), at(0)).unwrap();
    }
    assert_eq!(answers(&db), 2);
}

#[test]
fn a_damaged_answer_is_an_error_and_takes_no_memory() {
    let good = Entry { at: 5, request: [1; 32], answer: SavedAnswer::default() }.write().unwrap();
    assert!(Entry::read(&good).is_ok());
    let with = |ids: &str| {
        let answer = r#"{"inserted":0,"updated":0,"deleted":0,"had_defaults":false,"ids":"#;
        Entry::read(&[&good[..HEAD], answer.as_bytes(), ids.as_bytes(), b"}"].concat())
    };
    assert!(with("[[1,1,1048576]]").is_ok());
    for ids in [
        "[[1,1,1048577]]",
        "[[1,1,1048576],[1,1,1]]",
        "[[1,18446744073709551615,2]]",
        "[[1,1,0]]",
        "[[1,1]]",
    ] {
        assert!(with(ids).is_err(), "{ids}");
    }
    for end in 0..good.len() {
        assert!(Entry::read(&good[..end]).is_err(), "{end}");
    }
}

#[test]
fn after_a_rename_an_answer_belongs_to_the_numbers_of_its_collections() {
    let db = database(&Disk::default());
    save(&db, key(1, 1), at(0)).unwrap();
    db.change_alone(|w| {
        w.rename_field("items", "name", "title")?;
        w.rename_field("items", "title", "name").map(drop)
    })
    .unwrap();
    save(&db, key(1, 2), at(0)).unwrap();
    db.change_alone(|w| w.create_collection("other", vec![Field::new("a", Type::Int)])).unwrap();
    let saved = |id: u8| match db.read().unwrap().known(&key(1, id), at(1)).unwrap() {
        Known::Saved(answer) => answer,
        other => panic!("{other:?}"),
    };
    // The first one is from before the first rename.
    assert_eq!((saved(1).collections, saved(2).collections), (None, Some(vec![0])));

    // What a client with this rule gets for both answers, and for some names in its old request.
    let look = |rule: &str| {
        let role = crate::Role { name: "some".into(), rule: rule.into() };
        db.change_alone(|w| w.set_roles(vec![role.clone()])).unwrap();
        db.change_alone(|w| {
            w.limit_to(&crate::Access { role: "some".into(), user: "me".into() })?;
            let answers = [1, 2].map(|id| w.can_have_answer(&saved(id)));
            Ok((answers, ["items", "things", "other"].map(|name| w.can_repeat(name))))
        })
        .unwrap()
    };
    assert_eq!(look("write items"), ([None, Some(true)], [true, false, false]));
    db.change_alone(|w| w.rename_collection("items", "things")).unwrap();
    assert_eq!(look("write things"), ([None, Some(true)], [true, true, false]));
    assert_eq!(look("read things"), ([Some(false); 2], [false; 3]));
    // Another collection has the old name now, and it does not help.
    db.change_alone(|w| {
        w.reuse_names(&["items".to_owned()])?;
        w.create_collection("items", vec![Field::new("a", Type::Int)])
    })
    .unwrap();
    let (answers, names) = look("write items; read things");
    assert_eq!((answers, names[0]), ([Some(false); 2], false));
    // The second one gets another name too. Now the old name is not one collection, so it says nothing
    // about the first answer, whatever the client can do with either of them.
    db.change_alone(|w| w.rename_collection("items", "people")).unwrap();
    for rule in ["write people; read things", "write people; write things"] {
        let (_, names) = look(rule);
        assert!(!names[0], "{rule}");
    }
    assert_eq!(look("write people; read things").0, [Some(false); 2]);
    db.check().unwrap();
}

#[test]
fn numbers_of_collections_have_one_form() {
    let with = |numbers: &[u32]| {
        let answer = SavedAnswer { collections: Some(numbers.to_vec()), ..SavedAnswer::default() };
        Entry { at: micros(at(0)), request: [1; 32], answer }.write().unwrap()
    };
    assert!(Entry::read(&with(&[])).is_ok() && Entry::read(&with(&[0, 2])).is_ok());
    assert!(Entry::read(&with(&[2, 0])).is_err() && Entry::read(&with(&[1, 1])).is_err());

    // Without the word of the feature in the file, no program wrote them.
    let db = database(&Disk::default());
    save(&db, key(1, 1), at(0)).unwrap();
    damage(&db, &with(&[0]), false);
    assert!(db.check().is_err());
    db.change_alone(|w| w.rename_field("items", "name", "title").map(drop)).unwrap();
    db.check().unwrap();
}

/// Puts these bytes in the place of the answer of `key(1, 1)`.
fn damage(db: &Database, bytes: &[u8], removes_time: bool) {
    let mut writer = db.write().unwrap();
    writer.txn.put(ANSWERS_TREE, &key(1, 1).place(), bytes).unwrap();
    if removes_time {
        assert!(writer.txn.delete(TIMES_TREE, &key(1, 1).time(micros(at(0)))).unwrap());
    }
    writer.commit().unwrap();
}

/// A purge cannot know if a damaged answer has the id, so it fails. All else must go on.
#[test]
fn a_damaged_answer_stops_only_a_purge() {
    let bytes = |time: u64| [&time.to_be_bytes()[..], b"private"].concat();
    let time = micros(at(0));
    // The last value says if a later write removes the answer as an old one.
    for (time, removes_time, goes_away) in
        [(time, false, true), (time + 1, false, false), (time, true, false)]
    {
        let db = database(&Disk::default());
        save(&db, key(1, 1), at(0)).unwrap();
        damage(&db, &bytes(time), removes_time);

        let purge = || db.change(|writer| writer.purge("items", 1));
        let error = purge().unwrap_err().to_string();
        assert!(error.ends_with(": a saved answer is not valid"), "{error}");
        assert!(db.check().is_err() && save(&db, key(1, 1), at(0)).is_err());
        assert_eq!(count(&db), 1);

        let new = json!({ "name": "new" });
        db.change(move |writer| writer.insert_json("items", new.as_object().unwrap())).unwrap();
        assert_eq!(save(&db, key(1, 2), at(1)).unwrap(), (Known::New, true));
        assert_eq!(db.query("items", &QueryOptions::default()).unwrap().rows.len(), 3);

        pass(&db, 72);
        assert_eq!(save(&db, key(1, 3), at(100)).unwrap(), (Known::New, true));
        assert_eq!((purge().is_ok(), db.check().is_ok()), (goes_away, goes_away));
        assert_eq!(count(&db), if goes_away { 3 } else { 4 });
    }
}

#[test]
fn the_check_finds_an_answer_without_its_time() {
    for removes_time in [false, true] {
        let db = database(&Disk::default());
        save(&db, key(1, 1), at(0)).unwrap();
        assert!(db.check().is_ok());
        let tree = db.read().unwrap().tree(ANSWERS_TREE).unwrap().get(&key(1, 1).place());
        let mut bytes = tree.unwrap().unwrap().to_vec();
        if !removes_time {
            bytes[7] ^= 1;
        }
        damage(&db, &bytes, removes_time);
        assert!(db.check().is_err(), "{removes_time}");
    }
}

/// After a power cut at any moment, the client sends its write again. It must be there one time.
#[test]
fn a_power_cut_never_parts_a_write_from_its_key() {
    let more = std::env::var("LOBSTER_MORE").map_or(1, |n| n.parse::<u64>().unwrap());
    let mut seen = [false; 2];
    for seed in 1..=2 * more {
        let mut rng = Rng(seed * 104_729);
        let disk = Disk::new(Vec::new(), seed);
        let db = database(&disk);
        let mut saved = vec![disk.steps()];
        for i in 0..10 {
            save(&db, key(1, i), at(i.into())).unwrap();
            saved.push(disk.steps());
        }
        let (mut durable, mut pending) = (Vec::new(), Vec::new());
        for (step, event) in disk.log().iter().enumerate() {
            match event {
                Step::Write(offset, bytes) => pending.push((*offset, bytes.clone())),
                Step::Sync => {
                    for (offset, bytes) in pending.drain(..) {
                        write(&mut durable, offset, &bytes);
                    }
                }
            }
            if step + 1 < saved[0] {
                continue;
            }
            // The writes before this one have their answer. This one does not.
            let done = saved.partition_point(|steps| *steps <= step + 1) - 1;
            if done == 10 {
                break;
            }
            let db = open(&Disk::new(cut(&durable, &pending, &mut rng), 1));
            assert_eq!(count(&db), answers(&db), "step {step}");
            for i in 0..done {
                let known = db.read().unwrap().known(&key(1, i as u8), at(10)).unwrap();
                assert!(matches!(known, Known::Saved(_)), "step {step}: the answer {i} is gone");
            }
            let known = save(&db, key(1, done as u8), at(10)).unwrap().0;
            seen[usize::from(known == Known::New)] = true;
            assert_eq!((count(&db), answers(&db)), (done as u64 + 1, done as u64 + 1));
            let name = format!("{:?}", [done as u8; 16]);
            let query = format!("items | where name = \"{name}\"");
            let found = db.query(&query, &QueryOptions::default()).unwrap();
            assert_eq!(found.rows.len(), 1, "step {step}");
        }
    }
    assert_eq!(seen, [true, true], "a cut before and after the commit");
}
