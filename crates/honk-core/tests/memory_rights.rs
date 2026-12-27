//! The memory when a client imports, undoes, reads the history or gives another name.

#![allow(clippy::unwrap_used, clippy::panic, reason = "this is a test")]

mod common;
#[path = "common/notes.rs"]
mod notes;

use std::time::Duration;

use honk_core::{
    Database, ErrorCode, Field, NoteRight, QueryOptions, Recall, Role, Sight, State, Type, Writer,
};
use notes::*;
use serde_json::{Map, Value};

fn last_change(db: &Database) -> u64 {
    db.read().unwrap().changes(None, 1).unwrap()[0].number
}

fn topic(name: &str) -> Recall {
    Recall { topic: Some(name.into()), ..Recall::default() }
}

#[test]
fn only_the_owner_gives_back_a_note_of_the_owner() {
    let test = shop("memory-undo");
    let db = &test.db;
    let id = OWNER.remember(db, note("vat", "19%")).unwrap().id;
    OWNER.forget(db, id).unwrap();
    let of_owner = last_change(db);
    AGENT.remember(db, note("hours", "9 to 5")).unwrap();
    AGENT.forget(db, 2).unwrap();
    let of_agent = last_change(db);
    let undo = |client: Client, change| client.change(db, move |w| w.undo(change).map(drop));

    assert_eq!(code(undo(AGENT, of_owner)), ErrorCode::NotAllowed);
    assert_eq!(code(undo(SHOP, of_owner)), ErrorCode::NotAllowed);
    assert_eq!(code(undo(SHOP, of_agent)), ErrorCode::NotAllowed);
    assert!(AGENT.topics(db, everything()).is_empty());
    undo(AGENT, of_agent).unwrap();
    undo(OWNER, of_owner).unwrap();
    let found = AGENT.recall(db, topic("vat"));
    // The note has its writer again, and not the one of the undo.
    assert_eq!((&*found.notes[0].by, &*found.notes[0].role), ("alex", "admin"));
    let found = AGENT.recall(db, topic("hours"));
    assert_eq!((&*found.notes[0].by, &*found.notes[0].role), ("agent", "write"));
}

#[test]
fn a_role_gets_nothing_of_a_note_from_the_history() {
    let test = shop("memory-history");
    let db = &test.db;
    let id = SHOP.remember(db, note("vat", "19%")).unwrap().id;
    let view = db.read_as(SHOP.access().as_ref()).unwrap();
    let errors = |name: &str| {
        let states = view.record_history(name, id, 9).unwrap_err().to_string();
        states.replace(name, "NAME")
    };
    assert_eq!(errors("memories"), errors("missings"));
    assert_eq!(code(view.changes(None, 9)), ErrorCode::NotAllowed);
    // The owner sees who wrote it.
    let states = db.read().unwrap().record_history("memories", id, 9).unwrap();
    assert_eq!(states.len(), 1);
    assert!(matches!(states[0].before, State::Absent));
}

fn object(name: &str, value: impl Into<Value>) -> Map<String, Value> {
    Map::from_iter([(name.to_owned(), value.into())])
}

/// It can read and write all records, but it has no right to the notes.
const APP: Sight = Sight { access: None, notes: NoteRight::None };

#[test]
fn a_client_without_the_right_gets_nothing_of_a_note() {
    let test = shop("memory-app");
    let db = &test.db;
    let insert = |w: &mut Writer<'_>| w.insert_json("orders", &object("total", 5));
    db.change(insert).unwrap();
    let before = last_change(db);
    AGENT.remember(db, about("orders", "vat", "giraffe")).unwrap();
    let of_note = last_change(db);
    db.change(move |w| {
        insert(w)?;
        w.remember(&note("both", "zebra"), true).map(drop)
    })
    .unwrap();
    let of_both = last_change(db);

    let view = db.read_for(&APP).unwrap();
    assert!(view.memory().is_none() && !view.can_remember());
    assert_eq!(view.recall(&everything()).unwrap(), honk_core::Recalled::default());
    assert!(view.catalog().collections.iter().all(|c| ["orders", "salaries"].contains(&&*c.name)));
    let same = |of: &dyn Fn(&str) -> String| {
        assert_eq!(
            of("memories").replace("memories", "NAME"),
            of("missings").replace("missings", "NAME")
        );
    };
    same(&|name| format!("{:?}", view.query(name, &QueryOptions::default()).unwrap_err()));
    same(&|name| format!("{:?}", view.record_history(name, 1, 9).unwrap_err()));

    // The history has no line for a change of notes only, and a lower number for the other one.
    let lines = view.changes(None, 9).unwrap();
    assert!(lines.iter().all(|line| line.number != of_note));
    assert_eq!((lines[0].number, lines[0].records), (of_both, 1));
    assert!(view.change(of_note).is_err());
    assert!(view.changed_records(of_note, 9).is_err());
    let records = format!("{:?}", view.changed_records(of_both, 9).unwrap());
    assert!(!records.contains("zebra") && !records.contains("memories"), "{records}");
    assert_eq!(view.changes(Some(of_note), 1).unwrap()[0].number, before);

    // Each write that names the memory fails as for a name that is not there.
    let run = |change: &dyn Fn(&mut Writer<'_>) -> honk_core::Result<()>| {
        let mut writer = db.write().unwrap();
        writer.limit_for(&APP).unwrap();
        let error = change(&mut writer).unwrap_err();
        format!("{error:?}")
    };
    let record = object("text", "a");
    same(&|name| run(&|w| w.insert_json(name, &record).map(drop)));
    same(&|name| run(&|w| w.update_json(name, 1, &record).map(drop)));
    same(&|name| run(&|w| w.delete(name, 1)));
    same(&|name| run(&|w| w.create_index(name, "text")));
    same(&|name| run(&|w| w.rename_collection(name, "other").map(drop)));
    same(&|name| run(&|w| w.rename_field(name, "text", "other").map(drop)));
    same(&|name| {
        run(&|w| w.create_collection("a", vec![Field::new("n", Type::Link(name.into()))]))
    });
    same(&|name| run(&|w| w.remember(&about(name, "a", "b"), false).map(drop)));
    let error = run(&|w| w.undo(of_note).map(drop));
    assert_eq!(error, format!("{:?}", view.change(of_note).unwrap_err()));
    let error = run(&|w| w.undo(of_both).map(drop));
    assert!(error.contains("NotAllowed") && !error.contains("note"), "{error}");
    // The name is refused in the same way when there is no memory.
    let empty = common::TestDb::new("memory-app-empty");
    let taken = |db: &Database| {
        let mut writer = db.write().unwrap();
        writer.limit_for(&APP).unwrap();
        format!("{:?}", writer.create_collection("memories", Vec::new()).unwrap_err())
    };
    assert_eq!(taken(db), taken(&empty.db));

    // The next change of the same transaction is of another client.
    let mut writer = db.write().unwrap();
    writer.limit_for(&APP).unwrap();
    insert(&mut writer).unwrap();
    drop(writer);
    AGENT.remember(db, note("later", "c")).unwrap();
    assert_eq!(AGENT.topics(db, everything()).len(), 3);
    db.check().unwrap();
}

#[test]
fn a_client_that_can_only_read_notes_changes_none() {
    let test = shop("memory-reader");
    let db = &test.db;
    AGENT.remember(db, note("vat", "19%")).unwrap();
    let of_note = last_change(db);
    let sight = Sight { access: None, notes: NoteRight::Read };
    let view = db.read_for(&sight).unwrap();
    assert_eq!(view.recall(&everything()).unwrap(), AGENT.recall(db, everything()));
    assert!(!view.can_remember() && view.change(of_note).is_ok());
    let run = |change: &dyn Fn(&mut Writer<'_>) -> honk_core::Result<()>| {
        let mut writer = db.write().unwrap();
        writer.limit_for(&sight).unwrap();
        code(change(&mut writer))
    };
    assert_eq!(run(&|w| w.remember(&note("a", "b"), false).map(drop)), ErrorCode::NotAllowed);
    assert_eq!(run(&|w| w.forget(1, None, false)), ErrorCode::NotAllowed);
    assert_eq!(run(&|w| w.undo(of_note).map(drop)), ErrorCode::NotAllowed);
    assert_eq!(run(&|w| w.check_note_right()), ErrorCode::NotAllowed);
}

#[test]
fn a_new_name_of_the_memory_changes_nothing_for_its_clients() {
    let test = shop("memory-rename");
    let db = &test.db;
    SHOP.remember(db, note("mine", "a")).unwrap();
    AGENT.remember(db, note("ours", "b")).unwrap();
    let rename = |w: &mut Writer<'_>| w.rename_collection("memories", "notebook").map(drop);

    assert_eq!(code(AGENT.change(db, rename)), ErrorCode::OwnerOnly);
    assert_eq!(code(SHOP.change(db, rename)), ErrorCode::NotAllowed);
    let before = [SHOP, GUEST, AGENT].map(|client| client.recall(db, everything()));
    OWNER.change(db, rename).unwrap();
    let after = [SHOP, GUEST, AGENT].map(|client| client.recall(db, everything()));
    assert_eq!(before, after);
    let roles = db.read().unwrap().catalog().roles.clone();
    assert_eq!(roles[0].rule, "read orders; write notebook");

    SHOP.remember(db, note("next", "c")).unwrap();
    AGENT.forget(db, 2).unwrap();
    assert_eq!(code(OWNER.change(db, |w| w.create_memory(None))), ErrorCode::InvalidInput);
    // For a role, the old name and the new one are as a name that nobody has.
    let view = db.read_as(SHOP.access().as_ref()).unwrap();
    let error = |name: &str| view.query(name, &QueryOptions::default()).unwrap_err();
    let error = |name: &str| format!("{:?}", error(name)).replace(name, "NAMEXXXX");
    assert_eq!(error("memories"), error("missings"));
    assert_eq!(error("notebook"), error("missings"));
    db.check().unwrap();
}

/// The names of the memory are not free, but the error does not tell the reason. Without a memory of
/// this name, a client could make two collections with one name, and nobody could open the file.
#[test]
fn a_client_without_the_right_cannot_take_a_name_of_the_memory() {
    let test = shop("memory-names");
    let db = &test.db;
    for (from, to) in [("memories", "notebook"), ("notebook", "knowledge")] {
        db.change(move |w| w.rename_collection(from, to).map(drop)).unwrap();
    }
    let of_rename = last_change(db);
    db.change(|w| w.rename_collection("salaries", "wages").map(drop)).unwrap();
    db.change(|w| w.create_collection("mine", Vec::new())).unwrap();
    let run = |change: &dyn Fn(&mut Writer<'_>) -> honk_core::Result<()>| {
        let mut writer = db.write().unwrap();
        writer.limit_for(&APP).unwrap();
        writer.keep_roles();
        let error = change(&mut writer).unwrap_err();
        // The server saves the other changes of the same transaction.
        writer.commit().unwrap();
        db.check().unwrap();
        format!("{error:?}")
    };
    // `salaries` is an old name that has nothing to do with the memory.
    let of_old = run(&|w| w.rename_collection("mine", "salaries").map(drop));
    assert!(of_old.contains("NameRetired"), "{of_old}");
    for name in ["notebook", "knowledge"] {
        let wanted = of_old.replace("salaries", name);
        assert_eq!(run(&|w| w.rename_collection("mine", name).map(drop)), wanted);
        assert_eq!(run(&|w| w.create_collection(name, Vec::new())), wanted);
    }
    // The history does not tell the names, also the ones between the first and the last.
    let view = db.read_for(&APP).unwrap();
    let line = view.change(of_rename).unwrap();
    assert!(line.renamed.is_empty());
    assert!(!format!("{:?}", view.changes(None, 99).unwrap()).contains("notebook"));
    let error = run(&|w| w.undo(of_rename).map(drop));
    assert!(error.contains("changed only the schema") && !error.contains("rename"), "{error}");
}

#[test]
fn nobody_changes_a_field_of_the_memory() {
    let test = shop("memory-field");
    for client in [OWNER, AGENT, SHOP] {
        let result = client.change(&test.db, |w| w.rename_field("memories", "by", "author"));
        let error = result.unwrap_err().to_string();
        assert_eq!(error.contains("memories"), client.1.is_none(), "{error}");
    }
}

#[test]
fn a_note_stays_with_its_collection_after_a_rename() {
    let test = shop("memory-about");
    let db = &test.db;
    AGENT.remember(db, about("orders", "late", "Call first")).unwrap();
    AGENT.remember(db, about("salaries", "bonus", "in May")).unwrap();
    AGENT.change(db, |w| w.rename_collection("salaries", "wages").map(drop)).unwrap();
    OWNER.change(db, |w| w.rename_collection("orders", "sales").map(drop)).unwrap();
    let of = |client: Client, name: &str| {
        let wanted = Recall { about: Some(name.into()), ..Recall::default() };
        client.topics(db, wanted)
    };
    assert_eq!(of(SHOP, "sales"), ["late"]);
    assert_eq!(of(AGENT, "wages"), ["bonus"]);
    assert_eq!(SHOP.topics(db, everything()), ["late"]);
    let found = SHOP.recall(db, topic("late"));
    assert_eq!(found.notes[0].about.as_deref(), Some("sales"));
    // Another collection that gets the old name does not get the notes.
    OWNER
        .change(db, |w| {
            w.reuse_names(&["orders".into()])?;
            w.create_collection("orders", vec![])
        })
        .unwrap();
    assert!(of(AGENT, "orders").is_empty());
    let late = about("orders", "late", "Another one");
    assert_eq!(AGENT.remember(db, late).unwrap().version, 1);
}

#[test]
fn a_role_that_reads_all_writes_only_its_own_notes() {
    let test = shop("memory-by-me");
    let db = &test.db;
    let rule = "read orders, memories; write memories where by = me()";
    let roles = vec![Role { name: "sales".into(), rule: rule.into() }];
    db.change(move |writer| writer.set_roles(roles.clone())).unwrap();
    let mine = SHOP.remember(db, note("a", "mine")).unwrap().id;
    let theirs = SHOP2.remember(db, note("b", "theirs")).unwrap().id;
    let ours = AGENT.remember(db, note("c", "for all")).unwrap().id;

    assert_eq!(SHOP.recall(db, everything()).notes.len(), 3);
    // It cannot delete or replace the note of another client, also with the right version.
    assert_eq!(code(SHOP.forget(db, theirs)), ErrorCode::NotAllowed);
    assert_eq!(code(SHOP.forget(db, ours)), ErrorCode::NotAllowed);
    let replace = honk_core::NewNote { replaces: Some(1), ..note("b", "mine now") };
    assert_eq!(code(SHOP.remember(db, replace)), ErrorCode::NotAllowed);
    SHOP.forget(db, mine).unwrap();
    assert_eq!(SHOP.recall(db, everything()).notes.len(), 2);
}

#[test]
fn a_role_can_select_notes_with_a_pattern_and_the_search_has_a_limit() {
    let test = shop("memory-pattern");
    let db = &test.db;
    OWNER.remember(db, note("price list", "It changes in May.")).unwrap();
    OWNER.remember(db, note("staff", "Nine people work here.")).unwrap();
    let rule = r#"read orders; write memories where topic matches "price.*""#;
    let role = Role { name: "sales".into(), rule: rule.into() };
    db.change(move |writer| writer.set_roles(vec![role.clone()])).unwrap();
    assert_eq!(SHOP.topics(db, Recall::default()), ["price list"]);
    SHOP.remember(db, note("price of tea", "It is 4 EUR.")).unwrap();
    assert_eq!(code(SHOP.remember(db, note("staff room", "x"))), ErrorCode::NotAllowed);
    for client in [SHOP, OWNER] {
        let view = db.read_as(client.access().as_ref()).unwrap();
        let wanted = Recall { timeout: Some(Duration::ZERO), ..Recall::default() };
        assert_eq!(code(view.recall(&wanted)), ErrorCode::QueryTimeout);
    }
}
