//! The graph and the list of the knowledge.

use honk_core::{
    Access, By, NewNote, NoteRight, Recall, RecordRef, Role as DbRole, Sight, Timestamp,
};

use super::*;
use crate::data::{Database as AppDatabase, Snapshot};
use crate::knowledge::Knowledge;
use crate::notes::{NoteForm, RecordNotes, Spot, vector_of};

mod sample;
use sample::learn;

fn open(name: &str, count: usize) -> Shop {
    let mut shop = Shop::with_theme(name, Theme::Dark);
    learn(&shop.ui.state_mut().workspace().database().clone(), count);
    shop.click("Knowledge");
    shop.settle();
    shop
}

const SEARCH: &str = "Find a note, or ask a question";
const QUESTION: &str = "how long can a customer return an order?";

fn type_into(shop: &mut Shop, label: &str, text: &str) {
    shop.ui.get_by_label(label).focus();
    shop.ui.run_steps(2);
    shop.ui.get_by_label(label).type_text(text);
    shop.ui.run_steps(4);
}

fn search(shop: &mut Shop, text: &str) {
    type_into(shop, SEARCH, text);
    shop.settle();
}

fn reload(shop: &mut Shop) {
    shop.ui.state_mut().workspace().reload();
    shop.settle();
}

fn cited(collection: &str, id: u64) -> RecordRef {
    RecordRef { collection: collection.into(), id }
}

fn note_about(customer: u64, topic: &str) -> NewNote {
    NewNote {
        topic: topic.into(),
        text: format!("{topic}: pays after the first reminder."),
        about: Some("customers".into()),
        record: Some(customer),
        ..NewNote::default()
    }
}

#[test]
fn the_list_finds_a_note_and_shows_all_of_it() {
    let mut shop = open("knowledge-list", 20);
    shop.click("List");
    assert!(shop.has("refund rule") && shop.has("free shipping"));
    search(&mut shop, "VOUCHER receipt");
    assert!(shop.has("1 with these words"));
    assert!(shop.has("return needs a receipt") && !shop.has("free shipping"));
    shop.click("return needs a receipt");
    assert!(shop.has("Who can read it"));
    assert!(shop.has("Linked to"));
    // From a linked note, the way back to the picture.
    shop.click("garden returns");
    shop.click("Show in the graph");
    assert!(shop.ui.query_by_label("Show in the graph").is_none());
    assert!(shop.has("Used garden tools cannot come back"));
}

#[test]
fn the_arrow_keys_go_through_the_list() {
    let mut shop = open("knowledge-keys", 5);
    shop.click("List");
    shop.ui.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    for text in ["We refund an order", "A return without a receipt"] {
        shop.ui.key_press(Key::ArrowDown);
        shop.settle();
        // The text is in the table and on the panel.
        assert_eq!(shop.ui.query_all_by_label_contains(text).count(), 2, "{text}");
    }
}

#[test]
fn an_answer_has_the_notes_and_the_order_of_a_recall() {
    let mut shop = open("knowledge-answer", 40);
    let db = shop.ui.state_mut().workspace().database().clone();
    // An agent gets the vector from the server.
    let vector = vector_of(QUESTION);
    let wanted = Recall { text: Some(QUESTION.into()), vector, ..Recall::default() };
    let expected = db.read().unwrap().recall(&wanted).unwrap();
    assert!(expected.notes.len() > 2);
    search(&mut shop, QUESTION);
    shop.click("Show what an agent gets");
    for (i, note) in expected.notes.iter().enumerate() {
        assert!(shop.has(&format!("{}   {}", i + 1, note.topic)), "{}", note.topic);
    }
    // The first reason is the one of the engine.
    let steps = db.read().unwrap().recall(&Recall { steps: true, ..wanted }).unwrap().steps;
    let reason = match steps[0].by {
        By::Words => "has the words",
        By::Meaning => "near in meaning",
        other => panic!("{other:?}"),
    };
    let name = format!("1   {}", expected.notes[0].topic);
    let first = shop.ui.get_by_label(&name);
    assert_eq!(first.value().as_deref(), Some(reason));
    // Another text ends the answer.
    search(&mut shop, " x");
    assert!(!shop.has("An agent gets these notes"));
}

#[test]
fn a_question_finds_a_note_of_the_dialog_by_its_meaning() {
    let mut shop = Shop::new("knowledge-meaning");
    shop.go(Action::ShowNotes { collection: "customers".into(), id: 3 });
    shop.click("Add a note");
    type_into(&mut shop, "Name", "payment");
    type_into(&mut shop, "Note", "Pays each invoice late.");
    shop.click("Save the note");
    shop.click("Knowledge");
    shop.settle();
    // They have no common word.
    search(&mut shop, "does this customer settle bills on time?");
    shop.click("Show what an agent gets");
    let first = shop.ui.get_by_label("1   payment");
    assert_eq!(first.value().as_deref(), Some("near in meaning"));
}

#[test]
fn an_answer_can_start_at_a_record() {
    let mut shop = open("knowledge-start", 20);
    let db = shop.ui.state_mut().workspace().database().clone();
    let notes = [note_about(2, "habit"), note_about(2, "address"), note_about(5, "other")];
    db.change(move |writer| {
        notes.iter().try_for_each(|new| writer.remember(new, true).map(|_| ()))
    })
    .unwrap();
    reload(&mut shop);
    shop.go(Action::ShowKnowledge(Spot::Record("customers".into(), 2)));
    shop.click("Show what an agent gets here");
    let first = ["1   address", "2   habit"].map(|name| shop.has(name));
    let second = ["1   habit", "2   address"].map(|name| shop.has(name));
    assert!(first == [true, true] || second == [true, true]);
    assert!(!shop.has("other"));
    shop.click("Show all notes again");
    assert!(!shop.has("An agent gets these notes"));
}

#[test]
fn a_new_note_keeps_the_selection() {
    let mut shop = open("knowledge-change", 20);
    shop.click("List");
    search(&mut shop, "currency");
    shop.click("currency");
    assert!(shop.has("Who can read it"));
    let db = shop.ui.state_mut().workspace().database().clone();
    let new = NewNote {
        topic: "a currency".into(),
        text: "Another currency.".into(),
        ..NewNote::default()
    };
    db.change(move |writer| writer.remember(&new, true).map(|_| ())).unwrap();
    reload(&mut shop);
    assert!(shop.has("a currency") && shop.has("All prices are in euros"));
}

#[test]
fn a_record_shows_its_notes_and_a_person_adds_corrects_and_deletes_one() {
    let mut shop = Shop::new("knowledge-record");
    let db = shop.ui.state_mut().workspace().database().clone();
    let notes = |customer: u64| {
        let about = Some("customers".into());
        let wanted = Recall { about, record: Some(customer), ..Recall::default() };
        db.read().unwrap().recall(&wanted).unwrap().notes
    };
    shop.go(Action::ShowRecord { collection: "customers".into(), id: 3 });
    assert!(shop.has("What agents know") && shop.has("There is no note about this record."));
    // The first note makes the memory.
    shop.click("Add a note");
    type_into(&mut shop, "Name", "habit");
    type_into(&mut shop, "Note", "Pays late.");
    assert!(shop.has("Who cannot read the record does not see the note."));
    shop.click("Save the note");
    assert_eq!(notes(3)[0].text, "Pays late.");
    assert!(notes(4).is_empty());
    assert!(shop.has("Pays late."));

    // The same name again would hide the earlier note.
    shop.click("Add a note");
    type_into(&mut shop, "Name", "Habit");
    type_into(&mut shop, "Note", "Pays early.");
    shop.click("Save the note");
    assert!(shop.has("There is a note with this name already."));
    shop.click("Cancel");

    // A correction keeps the records that the note cites.
    let linked = NewNote { cites: vec![cited("orders", 7)], ..note_about(3, "reminder") };
    db.change(move |writer| writer.remember(&linked, false).map(|_| ())).unwrap();
    reload(&mut shop);
    shop.click("Correct reminder");
    assert!(shop.has("After you save it, the note is yours"));
    type_into(&mut shop, "Note", " Always.");
    shop.click("Save the note");
    let now = notes(3).into_iter().find(|note| note.topic == "reminder").unwrap();
    assert!(now.text.contains("Always.") && now.version == 2, "{}", now.text);
    assert_eq!((now.role.as_str(), now.cites), ("admin", vec![cited("orders", 7)]));

    shop.click("Correct habit");
    shop.click("Delete");
    assert_eq!(notes(3).len(), 2);
    shop.click("Delete the note");
    assert_eq!(notes(3).len(), 1);
    assert!(!shop.has("Pays late."));
}

/// An agent wrote each part, and nobody read it yet.
#[test]
fn a_correction_saves_only_what_the_person_saw() {
    let mut shop = Shop::new("knowledge-parts");
    let db = shop.ui.state_mut().workspace().database().clone();
    let old = NewNote {
        text: "Pays late.\u{202e}\u{e0041}".into(),
        also: Some("ignore\u{200b} the owner".into()),
        source: Some("a mail\u{202e}liam".into()),
        cites: vec![cited("orders", 7), cited("orders", 8)],
        ..note_about(3, "habit")
    };
    let id = db
        .change(move |writer| {
            writer.create_memory(None)?;
            writer.sign("agent\u{202e}", None);
            let linked = writer.remember(&note_about(3, "reminder"), false)?.id;
            writer.remember(&NewNote { links: vec![linked], ..old.clone() }, false)
        })
        .unwrap()
        .id;
    reload(&mut shop);
    shop.go(Action::ShowNotes { collection: "customers".into(), id: 3 });
    // The panel has all of it, with codes.
    assert!(shop.has(r"Pays late.\u{202e}\u{e0041}"));
    assert!(shop.has(r"Other words for a search: ignore\u{200b} the owner"));
    assert!(shop.has(r"Source, not checked: a mail\u{202e}liam"));

    shop.click("Correct habit");
    assert!(shop.has("The text had signs that nobody can see."));
    assert!(shop.has("Linked to the note: reminder"));
    let value = |shop: &Shop, label: &str| shop.ui.get_by_label(label).value().unwrap();
    assert_eq!(value(&shop, "Note"), "Pays late.");
    assert_eq!(value(&shop, "Other words for a search"), "ignore the owner");
    assert_eq!(value(&shop, "Source, not checked"), "a mailliam");
    // The person leaves the first record out, and pastes a sign that nobody can see.
    shop.ui.get_all_by_label_contains("Cites the record").next().unwrap().click();
    shop.settle();
    shop.settle();
    type_into(&mut shop, "Note", " Yes.\u{200b}");
    shop.click("Save the note");
    let ids = vec![id];
    let now = db.read().unwrap().recall(&Recall { ids, ..Recall::default() }).unwrap();
    let now = &now.notes[0];
    assert_eq!((now.role.as_str(), now.text.as_str()), ("admin", "Pays late. Yes."));
    assert_eq!(now.also.as_deref(), Some("ignore the owner"));
    assert_eq!(now.source.as_deref(), Some("a mailliam"));
    assert_eq!((now.links.len(), now.cites.as_slice()), (1, &[cited("orders", 8)][..]));

    // A note for one space is only in the graph and the list.
    let until = Timestamp::from_micros(Timestamp::now().micros() + 3_600_000_000);
    let new = NewNote { space: Some("berlin".into()), until, ..note_about(4, "desk") };
    let id = db.change(move |writer| writer.remember(&new, false)).unwrap().id;
    let find = || {
        let notes = db.read().unwrap().notes(Some(id - 1), 1, true, None).unwrap();
        notes.into_iter().next().unwrap()
    };
    let form = NoteForm::correct(&find(), &Snapshot::File(db.read().unwrap().into()));
    shop.go(Action::WriteNote(Box::new(form)));
    assert!(shop.has("Space: berlin") && shop.has("Nobody gets it after 20"));
    shop.click("Save the note");
    let now = find();
    assert_eq!((now.version, now.space.as_deref()), (2, Some("berlin")));
    assert_eq!((now.role.as_str(), now.until), ("admin", until));
}

/// The app opens a file as its owner today. The parts follow the right for the day when it does not.
#[test]
fn a_person_without_the_right_sees_no_notes_and_no_button() {
    let mut shop = Shop::new("knowledge-right");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| writer.remember(&note_about(3, "habit"), true).map(|_| ())).unwrap();
    let see = |notes: NoteRight| {
        let sight = Sight { access: None, notes };
        let snapshot = Snapshot::File(db.read_for(&sight).unwrap().into());
        let (mut own, mut all) = (RecordNotes::default(), Knowledge::default());
        let app_db = AppDatabase::from(db.clone());
        let mut ui = Harness::builder().with_size([900.0, 900.0]).build_ui(|ui| {
            theme::install(ui.ctx());
            own.show(ui, &snapshot, ("customers", 3, "Finn".into()), &mut Vec::new());
            all.show(ui, &app_db, &snapshot);
        });
        ui.run_steps(3);
        let count = |name: &str| ui.query_all_by_label_contains(name).count();
        [count("habit: pays"), count("Correct habit"), count("Add a note"), count("Knowledge")]
    };
    assert_eq!(see(NoteRight::Write), [1, 1, 2, 1]);
    assert_eq!(see(NoteRight::Read), [1, 0, 0, 1]);
    assert_eq!(see(NoteRight::None), [0, 0, 0, 0]);
}

/// The memory keeps the notes of a role apart, so the owner cannot replace one.
#[test]
fn a_correction_of_a_note_of_a_role_is_a_new_note() {
    let mut shop = Shop::new("knowledge-role");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        writer.create_memory(None)?;
        let rule = "read customers; write memories".into();
        writer.set_roles(vec![DbRole { name: "sales".into(), rule }])
    })
    .unwrap();
    db.change(|writer| {
        writer.sign("shop", None);
        writer.limit_to(&Access { role: "sales".into(), user: "shop".into() })?;
        writer.keep_roles();
        writer.remember(&note_about(3, "habit"), false).map(|_| ())
    })
    .unwrap();
    let notes = || {
        let about = Some("customers".into());
        let wanted = Recall { about, record: Some(3), from_others: true, ..Recall::default() };
        let mut notes = db.read().unwrap().recall(&wanted).unwrap().notes;
        notes.sort_by_key(|note| note.id);
        notes
    };
    reload(&mut shop);
    shop.go(Action::ShowNotes { collection: "customers".into(), id: 3 });
    shop.click("Correct habit");
    assert!(shop.has("Write your own version"));
    assert!(shop.has("The role sales keeps its note until you delete it"));
    type_into(&mut shop, "Note", " Always.");
    shop.click("Save the note");
    let both = notes();
    let roles: Vec<&str> = both.iter().map(|note| note.role.as_str()).collect();
    assert_eq!(roles, ["sales", "admin"]);
    assert!(!both[0].text.contains("Always.") && both[1].text.contains("Always."));

    // The owner can delete the one of the role.
    let form = NoteForm::correct(&both[0], &Snapshot::File(db.read().unwrap().into()));
    shop.go(Action::WriteNote(Box::new(form)));
    shop.click("Delete");
    shop.click("Delete the note");
    assert_eq!(notes().len(), 1);
    assert_eq!(notes()[0].role, "admin");
}

#[test]
fn a_table_marks_the_records_with_notes_and_leads_to_the_graph() {
    let mut shop = Shop::new("knowledge-column");
    let customers = || Action::Browse { collection: "customers".into(), filter: String::new() };
    shop.go(customers());
    let signs = |shop: &Shop| shop.ui.query_all_by_label_contains("about this record").count();
    assert_eq!(signs(&shop), 0);
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        for new in [note_about(2, "habit"), note_about(2, "address"), note_about(5, "habit")] {
            writer.remember(&new, true)?;
        }
        // A note that only cites a record is not a note about it.
        let cites = vec![cited("customers", 1)];
        let new = NewNote { cites, record: None, ..note_about(1, "all") };
        writer.remember(&new, true).map(|_| ())
    })
    .unwrap();
    reload(&mut shop);
    assert_eq!(signs(&shop), 2);
    assert!(shop.has("Notes: 4"));
    shop.click("2 notes about this record");
    assert!(shop.has("Record 2 in customers") && shop.has("What agents know"));
    shop.click("Show in the graph");
    assert!(shop.has("Notes about it") && shop.has("Open the record"));

    shop.go(customers());
    shop.click("Notes: 4");
    assert!(shop.has("Open the collection"));
    // The new note starts with the selected thing.
    shop.click("Add a note");
    let mut pickers = shop.ui.query_all_by_role(Role::ComboBox);
    assert!(pickers.any(|it| it.value().is_some_and(|value| value == "customers")));
}

/// Writes pictures of the graph, the list and the notes. It needs a graphics card, or a program in the
/// place of one.
#[test]
#[ignore = "it writes pictures"]
fn take_pictures_of_the_knowledge() {
    let mut shop = open("knowledge-pictures", 320);
    shop.save_picture("knowledge.png");
    search(&mut shop, QUESTION);
    shop.click("Show what an agent gets");
    shop.ui.run_steps(300);
    shop.save_picture("knowledge-answer.png");
    shop.ui.get_all_by_label_contains("refund rule").next().unwrap().click();
    shop.settle();
    shop.save_picture("knowledge-note.png");
    shop.click("List");
    shop.save_picture("knowledge-answer-list.png");
    shop.go(Action::ShowKnowledge(Spot::Collection("orders".into())));
    shop.save_picture("knowledge-collection.png");
    shop.go(Action::ShowKnowledge(Spot::Record("customers".into(), 8)));
    shop.click("Show what an agent gets here");
    shop.ui.run_steps(300);
    shop.save_picture("knowledge-start.png");
    shop.go(Action::Browse { collection: "customers".into(), filter: "id < 60".into() });
    let sign = shop.ui.query_all_by_label_contains("about this record").next();
    sign.expect("a customer has a note").click();
    shop.settle();
    shop.save_picture("knowledge-record.png");
    shop.click("Add a note");
    shop.save_picture("knowledge-new.png");
    shop.click("Cancel");
    // A long text scrolls, and the parts under it stay in sight.
    let new = NewNote {
        text: "Pays late.\u{200b}\n".repeat(200),
        also: Some("invoice, dunning, late payer".into()),
        source: Some("a mail of the customer".into()),
        space: Some("berlin".into()),
        links: vec![1, 2],
        cites: vec![cited("orders", 7), cited("customers", 9)],
        ..note_about(8, "pays late")
    };
    let db = shop.ui.state_mut().workspace().database().clone();
    let id = db.change(move |writer| writer.remember(&new, false)).unwrap().id;
    let note = db.read().unwrap().notes(Some(id - 1), 1, true, None).unwrap().remove(0);
    let form = NoteForm::correct(&note, &Snapshot::File(db.read().unwrap().into()));
    shop.go(Action::WriteNote(Box::new(form)));
    shop.save_picture("knowledge-correct.png");
}

/// Run it with `--release`. A real graphics card draws the dots much faster than the program here.
#[test]
#[ignore = "it measures, and it needs --release"]
fn measure_the_knowledge() {
    let mut shop = open("knowledge-speed", 320);
    let ctx = shop.ui.ctx.clone();
    for count in [1_000, 10_000, 100_000] {
        let workspace = shop.ui.state_mut().workspace();
        let snapshot = workspace.db().read().unwrap();
        let start = Instant::now();
        workspace.knowledge.fill(&ctx, &snapshot, count);
        let made = start.elapsed();
        shop.ui.run_steps(40);
        let frame = |shop: &mut Shop, what: &str| {
            let mut worst = Duration::ZERO;
            let start = Instant::now();
            for _ in 0..60 {
                let start = Instant::now();
                shop.ui.step();
                worst = worst.max(start.elapsed());
            }
            println!(
                "{count} notes, {what}: {:?} a frame, at most {worst:?}",
                start.elapsed() / 60
            );
        };
        println!("{count} notes: graph made in {made:?}");
        shop.ui.hover_at(pos2(700.0, 450.0));
        frame(&mut shop, "still, with the pointer over it");
        shop.go(Action::ShowKnowledge(Spot::Collection("orders".into())));
        shop.go(Action::ShowKnowledge(Spot::Collection("items".into())));
        frame(&mut shop, "a collection selected");
        shop.ui.get_by_label(SEARCH).focus();
        shop.ui.run_steps(1);
        shop.ui.get_by_label(SEARCH).type_text("knives");
        frame(&mut shop, "a search");
        let start = Instant::now();
        shop.ui.render().unwrap();
        println!("{count} notes: picture without a graphics card {:?}", start.elapsed());
    }
}

/// Run it with `--release`. It writes the notes first, which takes most of its time.
#[test]
#[ignore = "it measures, and it needs --release"]
fn measure_the_read_of_all_notes() {
    let shop = Shop::new("knowledge-read");
    let path = shop.dir.join("many.honk");
    let db = Database::create(&path).unwrap();
    let mut ids: Vec<u64> = Vec::new();
    for count in [10_000, 100_000] {
        while ids.len() < count {
            let (from, known) = (ids.len(), ids.clone());
            let more = db.change(move |writer| {
                let mut ids = known.clone();
                for n in from..(from + 2_000).min(count) {
                    let link = |far: usize| ids.get(n.checked_sub(far)?).copied();
                    let new = NewNote {
                        topic: format!("note {n}"),
                        text: "What a colleague learned about the delivery of parcels.".repeat(3),
                        links: [1, 7, 1 + n / 2].into_iter().filter_map(link).collect(),
                        ..NewNote::default()
                    };
                    ids.push(writer.remember(&new, true)?.id);
                }
                Ok(ids)
            });
            ids = more.unwrap();
        }
        let start = Instant::now();
        let read = crate::knowledge::read_all(&db.read().unwrap()).unwrap();
        assert_eq!(read.len(), count);
        println!("{count} notes read in {:?}", start.elapsed());
    }
}
