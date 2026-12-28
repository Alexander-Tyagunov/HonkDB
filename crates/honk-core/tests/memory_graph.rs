//! The read of all notes in pages: it gives a client the same notes as a recall, and no others.

#![allow(clippy::unwrap_used, clippy::panic, reason = "this is a test")]

mod common;
#[path = "common/notes.rs"]
mod notes;

use honk_core::{Database, NewNote, Note, NoteRight, Recall, RecordRef, Sight, Timestamp, Value};
use notes::*;

/// All notes of a client, two in each page.
fn all_notes(client: Client, db: &Database, from_others: bool) -> Vec<Note> {
    let snapshot = db.read_as(client.access().as_ref()).unwrap();
    let mut notes: Vec<Note> = Vec::new();
    loop {
        let after = notes.last().map(|note| note.id);
        let page = snapshot.notes(after, 2, from_others, None).unwrap();
        assert!(page.len() <= 2);
        if page.is_empty() {
            return notes;
        }
        notes.extend(page);
    }
}

#[test]
fn a_client_gets_the_same_notes_and_links_as_from_a_recall() {
    let test = shop("memory-graph");
    let db = &test.db;
    let links = |note: NewNote, links: &[u64]| NewNote { links: links.to_vec(), ..note };
    let pay = OWNER.remember(db, about("salaries", "pay", "On Friday.")).unwrap().id;
    let late = AGENT.remember(db, links(about("orders", "late", "Call."), &[pay])).unwrap().id;
    let own = SHOP.remember(db, links(note("miller", "Gets 20%."), &[late])).unwrap().id;
    OWNER.remember(db, links(note("hours", "9 to 5."), &[pay, late])).unwrap();
    SHOP2.remember(db, links(about("orders", "stock", "Low."), &[own, late])).unwrap();
    let order = |total: &'static str| {
        db.change(move |writer| {
            writer.insert("orders", None, &[Value::Decimal(total.parse().unwrap())])
        })
    };
    let (kept, gone) = (order("5").unwrap(), order("6").unwrap());
    let cite = |collection: &str, id| RecordRef { collection: collection.into(), id };
    let secret = db.change(|writer| writer.insert("salaries", None, &[Value::Null])).unwrap();
    let cites = vec![cite("orders", kept), cite("salaries", secret), cite("orders", gone)];
    let ours = NewNote { record: Some(kept), cites, ..about("orders", "ours", "Rush.") };
    AGENT.remember(db, ours).unwrap();
    AGENT.remember(db, NewNote { record: Some(gone), ..about("orders", "old", "Rush.") }).unwrap();
    AGENT
        .remember(db, NewNote { record: Some(secret), ..about("salaries", "raise", "In May.") })
        .unwrap();
    db.change(move |writer| writer.delete("orders", gone).map(|_| ())).unwrap();
    let soon = Timestamp::from_micros(Timestamp::now().micros() + 300_000);
    AGENT.remember(db, NewNote { until: soon, ..note("sale", "20% off.") }).unwrap();
    assert_eq!(all_notes(OWNER, db, true).len(), 8);
    std::thread::sleep(std::time::Duration::from_millis(400));

    for client in [OWNER, AGENT, SHOP, SHOP2, GUEST] {
        for from_others in [false, true] {
            let wanted = Recall { from_others, ..everything() };
            let mut recalled = client.recall(db, wanted).notes;
            recalled.sort_by_key(|note| note.id);
            assert_eq!(all_notes(client, db, from_others), recalled, "{}", client.0);
        }
    }
    // The hidden note is also not in a link.
    let topics = |client| -> Vec<(String, usize)> {
        let notes = all_notes(client, db, true).into_iter();
        notes.map(|note| (note.topic, note.links.len())).collect()
    };
    let seen = |notes: &[(&str, usize)]| -> Vec<(String, usize)> {
        notes.iter().map(|(topic, links)| ((*topic).to_owned(), *links)).collect()
    };
    assert_eq!(topics(GUEST), seen(&[("late", 0), ("hours", 1), ("ours", 0)]));
    assert_eq!(
        topics(SHOP),
        seen(&[("late", 0), ("miller", 1), ("hours", 1), ("stock", 2), ("ours", 0)])
    );
    // A role does not see that the note also cites a hidden record.
    let cited = |client| {
        let mut notes = all_notes(client, db, true).into_iter();
        notes.find(|note| note.topic == "ours").map(|note| note.cites.len())
    };
    assert_eq!((cited(OWNER), cited(SHOP)), (Some(2), Some(1)));
}

/// The right to the notes is separate from the one to the records.
#[test]
fn a_client_without_the_right_to_the_notes_gets_none() {
    let test = shop("memory-graph-right");
    let db = &test.db;
    let order = db
        .change(|writer| writer.insert("orders", None, &[Value::Decimal("5".parse().unwrap())]))
        .unwrap();
    OWNER.remember(db, NewNote { record: Some(order), ..about("orders", "a", "b") }).unwrap();
    let empty = common::TestDb::new("memory-graph-right-none");
    for notes in [NoteRight::None, NoteRight::Read, NoteRight::Write] {
        let sight = Sight { access: None, notes };
        assert_eq!(empty.db.read_for(&sight).unwrap().note_right(), notes);
    }
    let see = |client: Client, notes| {
        let sight = Sight { access: client.access(), notes };
        let snapshot = db.read_for(&sight).unwrap();
        let count = snapshot.count_notes("orders", &[order], true, None).unwrap()[0];
        assert_eq!(snapshot.notes(None, 10, true, None).unwrap().len(), count as usize);
        (snapshot.note_right(), count)
    };
    assert_eq!(see(OWNER, NoteRight::Write), (NoteRight::Write, 1));
    assert_eq!(see(OWNER, NoteRight::Read), (NoteRight::Read, 1));
    assert_eq!(see(OWNER, NoteRight::None), (NoteRight::None, 0));
    // The rule of a role decides, and not the value of the client.
    let blind = Client("blind", Some("blind"), false);
    for notes in [NoteRight::None, NoteRight::Read, NoteRight::Write] {
        assert_eq!(see(SHOP, notes), (NoteRight::Write, 1));
        assert_eq!(see(GUEST, notes), (NoteRight::Read, 1));
        assert_eq!(see(blind, notes), (NoteRight::None, 0));
    }
}

#[test]
fn a_page_has_limits_and_a_database_without_memory_has_no_notes() {
    let test = shop("memory-graph-pages");
    let snapshot = test.db.read().unwrap();
    assert!(snapshot.notes(None, 10, true, None).unwrap().is_empty());
    AGENT.remember(&test.db, note("a", "b")).unwrap();
    let snapshot = test.db.read().unwrap();
    // A page has at least one note, so a client does not take an empty page for the end.
    assert_eq!(snapshot.notes(None, 0, true, None).unwrap().len(), 1);
    assert!(snapshot.notes(Some(u64::MAX), 10, true, None).unwrap().is_empty());
    let empty = common::TestDb::new("memory-graph-none");
    assert!(empty.db.read().unwrap().notes(None, 10, true, None).unwrap().is_empty());
}
