//! Notes about one record, and notes that cite records.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;
#[path = "common/notes.rs"]
mod notes;

use honk_core::{
    By, Database, ErrorCode, Field, Found, NewNote, NoteRight, Recall, Recalled, RecordRef, Role,
    Sight, Type, Value,
};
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
    // The note about all orders comes after it.
    assert_eq!((found.notes.len(), found.more), (2, 0));
    assert_eq!(found.notes[1].record, None);
    let note = &found.notes[0];
    assert_eq!((note.about.as_deref(), note.record), (Some("orders"), Some(1)));
    assert_eq!(note.text, "pays on time");
    assert_eq!(OWNER.recall(&test.db, of_record(3)).notes[0].text, "most pay in May");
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

/// The history can end before somebody purges a record, and then only its notes are left.
#[test]
fn a_purge_finds_the_notes_of_a_record_that_is_gone() {
    let test = shop("a_purge_finds_the_notes_of_a_record_that_is_gone");
    orders(&test.db, 2);
    OWNER.remember(&test.db, of(1, "habit", "zebedee pays late")).unwrap();
    OWNER.remember(&test.db, of(2, "habit", "pays early")).unwrap();
    test.db.change(|w| w.set_history(None)).unwrap();
    test.db.change(|w| w.delete("orders", 1)).unwrap();
    let has_zebedee = || {
        let view = test.db.read().unwrap();
        let mut notes = (1..9).filter_map(|id| view.get("memories", id).unwrap());
        notes.any(|note| note.value("text").unwrap() == Value::Str("zebedee pays late".into()))
    };
    assert!(has_zebedee());
    test.db.change(|w| w.purge("orders", 1)).unwrap();
    assert!(!has_zebedee());
    let again = test.db.change(|w| w.purge("orders", 1));
    assert_eq!(code(again), ErrorCode::RecordNotFound);
    assert_eq!(OWNER.topics(&test.db, everything()), ["habit"]);
    test.db.check().unwrap();
}

/// The notes about a record go away with it, and a client that must not know them learns nothing.
#[test]
fn a_purge_without_the_right_to_the_notes_removes_them_too() {
    let test = shop("a_purge_without_the_right_to_the_notes_removes_them_too");
    orders(&test.db, 3);
    for id in 1..3 {
        OWNER.remember(&test.db, of(id, "habit", "zebedee pays late")).unwrap();
    }
    let sight = Sight { access: None, notes: NoteRight::None };
    let purge = |id| {
        let sight = sight.clone();
        test.db.change(move |w| {
            w.limit_for(&sight)?;
            w.purge("orders", id)?;
            // The right is the same as before.
            assert_eq!(code(w.remember(&note("a", "b"), true)), ErrorCode::NotAllowed);
            Ok(())
        })
    };
    let old = test.db.read().unwrap();
    for _ in 0..2 {
        assert_eq!(old.recall(&ask("zebedee")).unwrap().notes.len(), 2);
    }
    purge(1).unwrap();
    assert_eq!(OWNER.recall(&test.db, ask("zebedee")).notes.len(), 1);
    let states = test.db.read().unwrap().record_history("memories", 1, 9).unwrap();
    assert!(!format!("{states:?}").contains("zebedee"), "{states:?}");
    // The record is gone and its note is not: the error is the same as without a note.
    test.db.change(|w| w.set_history(None)).unwrap();
    test.db.change(|w| w.delete("orders", 2)).unwrap();
    let error = |id| purge(id).unwrap_err().to_string().replace(&id.to_string(), "N");
    assert_eq!(error(2), error(9));
    // It starts at a record, and gets the same as in a database without notes.
    let view = test.db.read_for(&sight).unwrap();
    for record in [3, 9] {
        let wanted = Recall { about: Some("orders".into()), record: Some(record), ..everything() };
        assert_eq!(view.recall(&wanted).unwrap(), Recalled::default());
    }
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

/// Two customers, three orders of the first one, and a memory.
fn customers(name: &str) -> common::TestDb {
    let test = shop(name);
    test.db
        .change(|w| {
            w.create_collection("customers", vec![Field::new("name", Type::String)])?;
            let link = Field::new("customer", Type::Link("customers".into()));
            w.create_collection("bills", vec![link])?;
            for name in ["Anna", "Bob"] {
                w.insert("customers", None, &[Value::Str(name.into())])?;
            }
            for customer in [1, 1, 2] {
                w.insert("bills", None, &[Value::Int(customer)])?;
            }
            Ok(())
        })
        .unwrap();
    let on = |collection: &str, record, topic, text| NewNote {
        record,
        ..about(collection, topic, text)
    };
    for new in [
        note("tone", "write short letters"),
        on("customers", None, "vip", "a customer with a star is a vip"),
        on("customers", Some(1), "habit", "Anna pays late"),
        on("customers", Some(2), "habit", "Bob pays late"),
        on("bills", None, "reminder", "send a reminder after a week"),
        on("bills", Some(1), "promise", "she wants to pay on Monday"),
        on("bills", Some(2), "dispute", "the price is wrong"),
    ] {
        OWNER.remember(&test.db, new).unwrap();
    }
    test
}

fn of_bill(text: Option<&str>) -> Recall {
    Recall {
        text: text.map(str::to_owned),
        about: Some("bills".into()),
        record: Some(1),
        steps: true,
        ..everything()
    }
}

#[test]
fn a_recall_starts_at_a_record() {
    let test = customers("a_recall_starts_at_a_record");
    let found = OWNER.recall(&test.db, of_bill(None));
    let topics =
        |found: &Recalled| found.notes.iter().map(|note| note.topic.clone()).collect::<Vec<_>>();
    // The record, the customer that it links to, its collection, and the database.
    assert_eq!(topics(&found), ["promise", "habit", "reminder", "tone"]);
    assert_eq!((found.notes[1].text.as_str(), found.more), ("Anna pays late", 0));
    let ways: Vec<_> = found.steps.iter().map(|step| (step.from, step.by)).collect();
    assert_eq!(
        ways,
        [
            (None, By::Start),
            (Some(0), By::Data),
            (Some(0), By::About),
            (Some(1), By::About),
            (None, By::About),
            (None, By::About)
        ]
    );
    assert_eq!(found.steps[1].found, Found::Record(cite("customers", 1)));
    // With a question, the best one is first, and the notes about the record are always there.
    let found = OWNER.recall(&test.db, of_bill(Some("late")));
    assert_eq!(topics(&found), ["habit", "promise"]);
    assert_eq!(found.steps[2].by, By::Words);
    assert!(found.steps[2].score > 0.0);
    assert_eq!((found.steps[3].from, found.steps[3].by), (Some(0), By::About));
    let alone = Recall { about: None, ..of_bill(None) };
    assert!(test.db.read().unwrap().recall(&alone).is_err());
}

#[test]
fn a_recall_goes_through_no_hidden_record() {
    let test = customers("a_recall_goes_through_no_hidden_record");
    let rule = "read bills; write memories";
    let role = Role { name: "sales".into(), rule: rule.into() };
    test.db.change(move |w| w.set_roles(vec![role.clone()])).unwrap();
    let found = SHOP.recall(&test.db, of_bill(None));
    let topics: Vec<_> = found.notes.iter().map(|note| note.topic.as_str()).collect();
    assert_eq!((topics, found.more), (vec!["promise", "reminder", "tone"], 0));
    assert!(!format!("{:?}", found.steps).contains("customers"));
}

#[test]
fn the_steps_show_a_link_between_notes() {
    let test = shop("the_steps_show_a_link_between_notes");
    let vat = OWNER.remember(&test.db, note("vat", "books have 7 percent")).unwrap().id;
    let rule = NewNote { links: vec![vat], ..note("refund rule", "14 days") };
    let rule = OWNER.remember(&test.db, rule).unwrap().id;
    let found = OWNER.recall(&test.db, Recall { steps: true, ..ask("refund") });
    let steps: Vec<_> =
        found.steps.iter().map(|step| (step.found.clone(), step.from, step.by)).collect();
    assert_eq!(
        steps,
        [(Found::Note(rule), None, By::Words), (Found::Note(vat), Some(0), By::Link)]
    );
    assert!(found.steps[0].score > found.steps[1].score);
    assert!(OWNER.recall(&test.db, ask("refund")).steps.is_empty());
    let one = Recall { ids: vec![vat, 99], ..Recall::default() };
    assert_eq!(OWNER.topics(&test.db, one), ["vat"]);
    let many = Recall { ids: (0..51).collect(), ..Recall::default() };
    assert!(test.db.read().unwrap().recall(&many).is_err());
}
