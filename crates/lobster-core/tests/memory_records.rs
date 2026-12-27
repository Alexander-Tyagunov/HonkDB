//! Notes about one record, and notes that cite records.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;
#[path = "common/notes.rs"]
mod notes;

use lobster_core::{Database, ErrorCode, NewNote, Recall, RecordRef, Role, Value};
use notes::*;

fn orders(db: &Database, count: usize) {
    db.change(move |w| {
        for total in 0..count {
            let total = Value::Decimal(total.to_string().parse().unwrap());
            w.insert("orders", None, &[total])?;
        }
        Ok(())
    })
    .unwrap();
}

fn of(id: u64, topic: &str, text: &str) -> NewNote {
    NewNote { record: Some(id), ..about("orders", topic, text) }
}

fn cite(collection: &str, id: u64) -> RecordRef {
    RecordRef { collection: collection.into(), id }
}

fn of_record(id: u64) -> Recall {
    Recall { about: Some("orders".into()), record: Some(id), ..everything() }
}

fn count(client: Client, db: &Database, ids: &[u64]) -> Vec<u32> {
    let view = db.read_as(client.access().as_ref()).unwrap();
    view.count_notes("orders", ids, false, None).unwrap()
}

/// Lets the role `sales` read only the orders with a total below 5: the ids 1 to 5.
fn small_orders(db: &Database) {
    let rule = "read orders where total < 5; write memories";
    let role = Role { name: "sales".into(), rule: rule.into() };
    db.change(move |w| w.set_roles(vec![role.clone()])).unwrap();
}

#[test]
fn each_record_has_its_own_notes() {
    let test = shop("each_record_has_its_own_notes");
    orders(&test.db, 3);
    let first = OWNER.remember(&test.db, of(1, "habit", "pays late")).unwrap();
    let second = OWNER.remember(&test.db, of(2, "habit", "pays early")).unwrap();
    OWNER.remember(&test.db, about("orders", "habit", "most pay in May")).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(code(OWNER.remember(&test.db, of(1, "habit", "other"))), ErrorCode::NoteExists);
    let other = NewNote { replaces: Some(1), ..of(1, "habit", "pays on time") };
    assert_eq!(OWNER.remember(&test.db, other).unwrap().id, first.id);

    let found = OWNER.recall(&test.db, of_record(1));
    assert_eq!((found.notes.len(), found.more), (1, 0));
    let note = &found.notes[0];
    assert_eq!((note.about.as_deref(), note.record), (Some("orders"), Some(1)));
    assert_eq!(note.text, "pays on time");
    assert_eq!(OWNER.topics(&test.db, of_record(3)), Vec::<String>::new());
    assert_eq!(count(OWNER, &test.db, &[1, 2, 3, 9]), [1, 1, 0, 0]);
    test.db.check().unwrap();
}

#[test]
fn a_note_needs_records_that_the_client_can_read() {
    let test = shop("a_note_needs_records_that_the_client_can_read");
    orders(&test.db, 9);
    small_orders(&test.db);
    let missing = |note: NewNote| {
        for client in [OWNER, SHOP] {
            assert_eq!(code(client.remember(&test.db, note.clone())), ErrorCode::RecordNotFound);
        }
    };
    missing(of(99, "a", "b"));
    missing(NewNote { cites: vec![cite("orders", 99)], ..note("a", "b") });
    // A hidden record gives the error of a missing one.
    let text = |id| SHOP.remember(&test.db, of(id, "a", "b")).unwrap_err().to_string();
    assert_eq!(text(7).replace('7', "99"), text(99));
    let cites = |id| NewNote { cites: vec![cite("orders", id)], ..note("a", "b") };
    let text = |id| SHOP.remember(&test.db, cites(id)).unwrap_err().to_string();
    assert_eq!(text(7).replace('7', "99"), text(99));
    let alone = NewNote { record: Some(1), ..note("a", "b") };
    assert_eq!(code(OWNER.remember(&test.db, alone)), ErrorCode::InvalidValue);
    let many = (1..=9).map(|id| cite("orders", id)).collect();
    let many = NewNote { cites: many, ..note("a", "b") };
    assert_eq!(code(OWNER.remember(&test.db, many)), ErrorCode::InvalidValue);
    let memory = NewNote { cites: vec![cite("memories", 1)], ..note("a", "b") };
    assert!(OWNER.remember(&test.db, memory).is_err());
    SHOP.remember(&test.db, of(2, "a", "b")).unwrap();
}

#[test]
fn a_role_gets_nothing_of_a_note_about_a_hidden_record() {
    let test = shop("a_role_gets_nothing_of_a_note_about_a_hidden_record");
    let without = shop("a_role_gets_nothing_of_a_note_about_a_hidden_record_2");
    for test in [&test, &without] {
        orders(&test.db, 9);
        small_orders(&test.db);
    }
    // The same ids in both databases, but the second one has a note that nobody can find.
    for id in 1..=9 {
        let text = if id > 5 { "refund refund soup" } else { "refund in cash" };
        let saved = OWNER.remember(&test.db, of(id, "refund", text)).unwrap();
        let other = if id > 5 { of(id, "x", "y") } else { of(id, "refund", text) };
        assert_eq!(OWNER.remember(&without.db, other).unwrap().id, saved.id);
    }
    for test in [&test, &without] {
        let new = NewNote {
            links: vec![2, 7],
            cites: vec![cite("orders", 3), cite("orders", 8)],
            ..note("refund rule", "refund after a call")
        };
        OWNER.remember(&test.db, new).unwrap();
    }
    for wanted in [ask("refund soup"), ask("refund"), everything(), of_record(2)] {
        let answer = SHOP.recall(&test.db, wanted.clone());
        let mut expected = SHOP.recall(&without.db, wanted);
        for (note, same) in answer.notes.iter().zip(&mut expected.notes) {
            (same.created, same.updated) = (note.created, note.updated);
        }
        assert_eq!(answer, expected);
        for note in &answer.notes {
            assert!(note.record.is_none_or(|id| id <= 5), "{note:?}");
            if note.topic == "refund rule" {
                assert_eq!(
                    (&note.links[..], &note.cites[..]),
                    (&[2][..], &[cite("orders", 3)][..])
                );
            }
        }
    }
    assert_eq!(count(SHOP, &test.db, &[5, 6, 99]), [1, 0, 0]);
    assert_eq!(count(OWNER, &test.db, &[5, 6, 99]), [1, 1, 0]);
    let error = |id| {
        let view = test.db.read_as(SHOP.access().as_ref()).unwrap();
        view.recall(&of_record(id)).unwrap_err().to_string()
    };
    assert_eq!(error(7).replace('7', "99"), error(99));
    // It cannot be changed, forgotten or linked either.
    let id = OWNER.recall(&test.db, of_record(7)).notes[0].id;
    assert_eq!(code(SHOP.forget(&test.db, id)), ErrorCode::RecordNotFound);
    let link = NewNote { links: vec![id], ..note("a", "b") };
    assert_eq!(code(SHOP.remember(&test.db, link)), ErrorCode::RecordNotFound);
}

#[test]
fn a_note_goes_and_comes_back_with_its_record() {
    let test = shop("a_note_goes_and_comes_back_with_its_record");
    orders(&test.db, 2);
    OWNER.remember(&test.db, of(1, "habit", "pays late")).unwrap();
    let cites = NewNote { cites: vec![cite("orders", 1)], ..note("rule", "call first") };
    OWNER.remember(&test.db, cites).unwrap();
    let topics = || OWNER.topics(&test.db, ask("late call"));
    assert_eq!(topics().len(), 2);
    test.db.change(|w| w.delete("orders", 1)).unwrap();
    assert_eq!(topics(), ["rule"]);
    assert!(OWNER.recall(&test.db, ask("call")).notes[0].cites.is_empty());
    let last = test.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    test.db.change(move |w| w.undo(last).map(drop)).unwrap();
    assert_eq!(topics().len(), 2);
    assert_eq!(OWNER.recall(&test.db, ask("call")).notes[0].cites, [cite("orders", 1)]);
    // The names are the ones of today.
    test.db.change(|w| w.rename_collection("orders", "sales").map(drop)).unwrap();
    assert_eq!(OWNER.recall(&test.db, ask("call")).notes[0].cites, [cite("sales", 1)]);
}

#[test]
fn a_purge_of_a_record_purges_its_notes() {
    let test = shop("a_purge_of_a_record_purges_its_notes");
    orders(&test.db, 2);
    let id = OWNER.remember(&test.db, of(1, "habit", "zebedee pays late")).unwrap().id;
    SHOP.remember(&test.db, of(1, "wish", "zebedee likes tea")).unwrap();
    OWNER.remember(&test.db, of(2, "habit", "pays early")).unwrap();
    // Without the right of the owner, a normal delete of a note is an error, but not this one.
    test.db.change(|w| w.delete("orders", 1)).unwrap();
    AGENT.change(&test.db, |w| w.purge("orders", 1)).unwrap();
    let view = test.db.read().unwrap();
    assert!(view.get("memories", id).unwrap().is_none());
    let states = view.record_history("memories", id, 9).unwrap();
    assert!(!format!("{states:?}").contains("zebedee"), "{states:?}");
    assert_eq!(OWNER.topics(&test.db, everything()), ["habit"]);
    test.db.check().unwrap();
}

#[test]
fn the_schema_shows_no_note_about_one_record() {
    let test = shop("the_schema_shows_no_note_about_one_record");
    orders(&test.db, 1);
    let pinned = |note: NewNote| NewNote { pinned: Some(true), ..note };
    OWNER.remember(&test.db, pinned(of(1, "habit", "pays late"))).unwrap();
    OWNER.remember(&test.db, pinned(note("rule", "call first"))).unwrap();
    let wanted = Recall { pinned: true, for_schema: true, ..everything() };
    let found = OWNER.recall(&test.db, wanted);
    assert_eq!((found.notes[0].topic.as_str(), found.notes.len(), found.more), ("rule", 1, 1));
}
