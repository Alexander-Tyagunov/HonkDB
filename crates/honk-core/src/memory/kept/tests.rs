//! The copy must give each client the same answers as the records.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

#[allow(dead_code, reason = "these tests need only random numbers")]
#[path = "../../../../honk-store/tests/common/mod.rs"]
mod common;
#[allow(dead_code, reason = "these tests need only the storage")]
#[path = "../../../../honk-store/tests/common/disk.rs"]
mod disk;

use common::Rng;
use disk::Disk;

use super::*;
use crate::{
    Access, Database, Field, History, NewNote, Note, NoteRight, Recall, Recalled, RecordRef, Role,
    Sight, Timestamp, Type, Value, Vector,
};

const WORDS: &[&str] = &[
    "refund", "refunds", "book", "office", "friday", "soup", "vat", "desk", "größe", "東京",
    "2025", "a", "x2é", "order", "orders", "ordinary",
];
/// The role of a client, and if it is the owner.
const CLIENTS: &[(Option<&str>, bool)] = &[
    (None, true),
    (None, false),
    (Some("sales"), false),
    (Some("other"), false),
    (Some("own"), false),
    (Some("guest"), false),
];

struct Random(Rng);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0.below(most as u64) as usize
    }

    fn text(&mut self) -> String {
        let count = 1 + self.below(6);
        (0..count).map(|_| WORDS[self.below(WORDS.len())]).collect::<Vec<_>>().join(" ")
    }

    fn one<T: std::marker::Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    fn vector(&mut self) -> Option<Vector> {
        let model = self.one(&[None, Some("m"), Some("all-MiniLM-L6-v2")])?;
        let count = self.one(&[3, 3, 40]);
        let values = (0..count).map(|_| self.below(9) as f32 - 3.9).collect();
        Some(Vector { model: model.into(), values })
    }

    fn note(&mut self, last: u64) -> NewNote {
        let links = (0..self.below(4)).map(|_| 1 + self.below(last as usize + 1) as u64).collect();
        let about = self.one(&[None, None, Some("orders"), Some("salaries")]);
        let of_orders = about == Some("orders") && self.below(2) == 0;
        let cite = RecordRef { collection: "orders".into(), id: 1 + self.below(6) as u64 };
        NewNote {
            record: of_orders.then(|| 1 + self.below(6) as u64),
            cites: (self.below(4) == 0).then_some(cite).into_iter().collect(),
            topic: format!("{} {}", self.one(&WORDS[..5]), self.below(6)),
            text: self.text(),
            also: self.one(&[None, Some("soup desk")]).map(str::to_owned),
            about: about.map(str::to_owned),
            space: self.one(&[None, None, Some("user:1")]).map(str::to_owned),
            pinned: Some(self.below(5) == 0),
            links,
            vector: self.vector(),
            ..NewNote::default()
        }
    }

    fn question(&mut self) -> Recall {
        let about = self.one(&[None, None, None, Some("orders")]);
        let has_record = about.is_some() && self.below(3) == 0;
        let ids = if self.below(9) == 0 { 3 } else { 0 };
        Recall {
            record: has_record.then(|| 1 + self.below(6) as u64),
            ids: (0..ids).map(|_| self.below(40) as u64).collect(),
            steps: self.below(2) == 0,
            text: (self.below(4) > 0).then(|| self.text()),
            vector: self.vector(),
            topic: (self.below(9) == 0).then(|| "refund 3".to_owned()),
            about: about.map(str::to_owned),
            space: self.one(&[None, Some("user:1")]).map(str::to_owned),
            pinned: self.below(9) == 0,
            from_others: self.below(2) == 0,
            for_schema: self.below(9) == 0,
            limit: self.one(&[None, Some(1), Some(50)]),
            max_bytes: self.one(&[None, Some(100)]),
            timeout: None,
        }
    }
}

fn change<T: Send + 'static>(
    db: &Database,
    (role, is_owner): (Option<&str>, bool),
    mut run: impl FnMut(&mut crate::Writer<'_>) -> Result<T> + Send + 'static,
) -> Result<T> {
    let access = role.map(|role| Access { role: role.into(), user: role.into() });
    db.change(move |writer| {
        writer.sign("somebody", None);
        if let Some(access) = &access {
            writer.limit_to(access)?;
        }
        if !is_owner {
            writer.keep_roles();
        }
        run(writer)
    })
}

fn set_roles(db: &Database, sales: &str) {
    let roles = [
        ("sales", sales),
        ("other", "read orders; write memories"),
        ("own", "read orders; write memories where role = \"own\" and version = 1"),
        ("guest", "read orders, memories"),
    ];
    let roles = roles.map(|(name, rule)| Role { name: name.into(), rule: rule.into() });
    db.change(move |writer| writer.set_roles(roles.to_vec())).unwrap();
}

fn shop() -> Database {
    let db = Database::create_in(Box::new(Disk::default())).unwrap();
    db.change(|writer| {
        for name in ["orders", "salaries"] {
            writer.create_collection(name, vec![Field::new("total", Type::Int)])?;
        }
        writer.create_memory(None)?;
        writer.set_history(Some(History { days: None }))
    })
    .unwrap();
    set_roles(&db, "read orders; write memories");
    db
}

fn view(db: &Database, role: Option<&str>) -> crate::Snapshot {
    db.read_as(role.map(|role| Access { role: role.into(), user: role.into() }).as_ref()).unwrap()
}

/// The question can name a record that the client cannot read.
type Answer = std::result::Result<Recalled, String>;

fn answer(view: &crate::Snapshot, wanted: &Recall) -> Answer {
    view.recall(wanted).map_err(|error| error.to_string())
}

/// The answer from the records: a first recall makes no copy.
fn from_records(view: &mut crate::Snapshot, wanted: &Recall) -> Answer {
    let copy = std::mem::take(&mut view.kept);
    let answer = answer(view, wanted);
    assert!(matches!(
        lock(&view.kept.copy).as_ref().map(|kept| &kept.all),
        Some(All::NotYet) | None
    ));
    view.kept = copy;
    answer
}

fn has_copy(db: &Database) -> bool {
    matches!(lock(&db.read().unwrap().kept.copy).as_ref(), Some(Kept { all: All::Here(_), .. }))
}

fn plain(topic: &str, text: &str) -> NewNote {
    NewNote { topic: topic.into(), text: text.into(), ..NewNote::default() }
}

fn topics(found: &Recalled) -> Vec<&str> {
    found.notes.iter().map(|note: &Note| note.topic.as_str()).collect()
}

fn ask(text: &str) -> Recall {
    Recall { text: Some(text.into()), limit: Some(50), ..Recall::default() }
}

#[test]
fn the_copy_gives_the_answers_of_the_records() {
    let mut random = Random(Rng(11));
    let mut with_notes = 0;
    for round in 0..12 {
        let db = shop();
        let mut old = Vec::new();
        for step in 0..60_u64 {
            for _ in 0..random.below(4) {
                let client = random.one(CLIENTS);
                let id = 1 + random.below(40) as u64;
                // Many of these are errors, and change nothing.
                let _ = match random.below(16) {
                    0 | 1 => change(&db, client, move |w| w.forget(id, None, client.1)),
                    2 => change(&db, (None, true), move |w| w.undo(id * 2).map(drop)),
                    3 => change(&db, (None, true), move |w| w.purge("memories", id)),
                    4 => {
                        let rules = [
                            "read orders; write memories",
                            "read orders, salaries, memories",
                            "read orders where total < 3; write memories",
                        ];
                        set_roles(&db, random.one(&rules));
                        Ok(())
                    }
                    5 => db.change(|w| {
                        w.insert("orders", None, &[Value::Int(1)])?;
                        w.insert("orders", None, &[Value::Int(5)]).map(drop)
                    }),
                    6 => db.change(move |w| w.delete("orders", 1 + id % 6)),
                    _ => {
                        let mut new = random.note(step);
                        change(&db, client, move |writer| {
                            let saved = writer.remember(&new, client.1);
                            new.replaces = Some(1);
                            saved.or_else(|_| writer.remember(&new, client.1)).map(drop)
                        })
                    }
                };
            }
            // The copy has the numbers of the collections, so another name changes nothing in it.
            let rename = |from: &'static str, to: &'static str| {
                db.change(move |w| w.rename_collection(from, to).map(drop)).unwrap();
            };
            if step % 7 == 0 {
                rename("orders", "sales");
            }
            for (role, _) in CLIENTS {
                let mut wanted = random.question();
                if step % 7 == 0 {
                    wanted.about = wanted.about.map(|_| "sales".to_owned());
                }
                let mut now = view(&db, *role);
                let expected = from_records(&mut now, &wanted);
                assert_eq!(answer(&now, &wanted), expected, "{round} {step} {wanted:?}");
                with_notes +=
                    usize::from(expected.as_ref().is_ok_and(|found| !found.notes.is_empty()));
                if random.below(20) == 0 {
                    old.push((now, wanted, expected));
                }
            }
            if step % 7 == 0 {
                rename("sales", "orders");
            }
            // A view from before the last changes still has its own answers.
            for (view, wanted, expected) in &old {
                assert_eq!(answer(view, wanted), *expected, "{round} {step} {wanted:?}");
            }
            old.truncate(4);
        }
        assert!(has_copy(&db));
        db.check().unwrap();
        hidden_notes_change_nothing(&db, CLIENTS[2 + round % 4].0, &mut random);
    }
    assert!(with_notes > 1_000, "{with_notes}");
}

/// Removes all that a client cannot read from the file. Its answers must stay the same.
fn hidden_notes_change_nothing(db: &Database, role: Option<&str>, random: &mut Random) {
    let before = view(db, role);
    let questions: Vec<_> = (0..200).map(|_| random.question()).collect();
    let answers: Vec<_> = questions.iter().map(|wanted| answer(&before, wanted)).collect();
    let shows = |id| {
        let spaces = [None, Some("user:1".to_owned())];
        let of = |space| Recall { ids: vec![id], space, ..Recall::default() };
        spaces.into_iter().any(|space| !before.recall(&of(space)).unwrap().notes.is_empty())
    };
    let owner = db.read().unwrap();
    for (name, is_hidden) in [
        ("memories", &(|id| !shows(id)) as &dyn Fn(u64) -> bool),
        ("orders", &|id| before.get("orders", id).unwrap().is_none()),
    ] {
        let exists = |id: &u64| owner.get(name, *id).unwrap().is_some();
        for id in (1..200).filter(exists).filter(|id| is_hidden(*id)) {
            change(db, (None, true), move |w| w.purge(name, id)).unwrap();
        }
    }
    let after = view(db, role);
    for (wanted, expected) in questions.iter().zip(answers) {
        assert_eq!(answer(&after, wanted), expected, "{role:?} {wanted:?}");
    }
}

#[test]
fn a_change_is_in_the_next_answer() {
    let db = shop();
    let owner = (None, true);
    let save = |new: NewNote| change(&db, owner, move |w| w.remember(&new, true)).unwrap().id;
    let of_sales = || view(&db, Some("sales")).recall(&ask("soup")).unwrap();
    let pay = NewNote { about: Some("salaries".into()), ..plain("pay", "soup money") };
    let menu = save(plain("menu", "soup"));
    save(pay);
    for _ in 0..3 {
        assert_eq!(topics(&of_sales()), ["menu"]);
    }
    assert!(has_copy(&db));
    set_roles(&db, "read orders, salaries, memories");
    assert_eq!(of_sales().notes.len(), 2);
    set_roles(&db, "read orders");
    assert!(of_sales().notes.is_empty());
    set_roles(&db, "read orders, memories");
    assert_eq!(topics(&of_sales()), ["menu"]);
    change(&db, owner, move |w| w.forget(menu, None, true)).unwrap();
    assert!(of_sales().notes.is_empty());
    let last = db.read().unwrap().changes(None, 1).unwrap()[0].number;
    change(&db, owner, move |w| w.undo(last).map(drop)).unwrap();
    assert_eq!(topics(&of_sales()), ["menu"]);
    // This note is over without a write.
    let soon = Timestamp::from_micros(Timestamp::now().micros() + 2_000_000);
    save(NewNote { until: soon, ..plain("today", "soup for two") });
    assert_eq!(of_sales().notes.len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(2_100));
    assert_eq!(topics(&of_sales()), ["menu"]);
}

#[test]
fn a_purge_leaves_no_word_in_the_copy() {
    let db = shop();
    let owner = (None, true);
    for new in [plain("menu", "soup"), plain("person", "somebody called zebedee")] {
        change(&db, owner, move |w| w.remember(&new, true)).unwrap();
    }
    let ask = |text| db.read().unwrap().recall(&ask(text)).unwrap().notes.len();
    let has_word = || {
        let view = db.read().unwrap();
        let kept = lock(&view.kept.copy);
        let Some(Kept { all: All::Here(copy), .. }) = kept.as_ref() else { return false };
        copy.has_word("zebedee")
    };
    assert_eq!((ask("zebedee"), ask("zebedee"), has_word()), (1, 1, true));
    let old = db.read().unwrap();
    change(&db, owner, |w| w.purge("memories", 2)).unwrap();
    assert!(!has_word() && !has_copy(&db));
    // A view from before the purge has its own answer, but it makes no copy again.
    let wanted = self::ask("zebedee");
    for _ in 0..3 {
        assert_eq!(old.recall(&wanted).unwrap().notes.len(), 1);
        assert!(!has_word() && !has_copy(&db));
    }
    assert_eq!((ask("soup"), ask("soup"), ask("zebedee")), (1, 1, 0));
    assert!(has_copy(&db) && !has_word());

    // A client without the right to the notes purges a record, and with it the notes about it.
    let new = NewNote {
        about: Some("orders".into()),
        record: Some(1),
        ..plain("person", "somebody called zebedee")
    };
    change(&db, owner, |w| w.insert("orders", None, &[Value::Int(1)]).map(drop)).unwrap();
    change(&db, owner, move |w| w.remember(&new, true)).unwrap();
    assert_eq!((ask("zebedee"), ask("zebedee"), has_word()), (1, 1, true));
    let old = db.read().unwrap();
    change(&db, owner, |w| {
        w.limit_for(&Sight { access: None, notes: NoteRight::None })?;
        w.purge("orders", 1)
    })
    .unwrap();
    for _ in 0..3 {
        assert!(!has_word() && !has_copy(&db));
        assert_eq!(old.recall(&wanted).unwrap().notes.len(), 1);
    }
    assert_eq!((ask("soup"), ask("soup"), ask("zebedee")), (1, 1, 0));

    // Without the history, a forgotten note is gone for ever.
    let new = plain("person", "somebody called zebedee");
    let id = change(&db, owner, move |w| w.remember(&new, true)).unwrap().id;
    assert_eq!(ask("zebedee"), 1);
    change(&db, owner, move |w| w.forget(id, None, true)).unwrap();
    assert_eq!(ask("zebedee"), 0);
    assert!(has_word());
    change(&db, owner, |w| w.set_history(None)).unwrap();
    assert!(!has_word() && !has_copy(&db));
}

#[test]
fn nobody_waits_for_a_new_copy() {
    let db = shop();
    let owner = (None, true);
    let new = plain("person", "somebody called zebedee");
    change(&db, owner, move |w| w.remember(&new, true)).unwrap();
    let start = |commit| {
        let place = Kept { collection: number(&db), commit, all: All::Reading };
        *lock(&db.notes.copy) = Some(place);
    };
    let view = db.read().unwrap();
    let records = view.records(view.catalog().memory().unwrap()).unwrap();
    let wanted = ask("zebedee");

    // Another recall makes the copy, and this one has its answer from the records.
    start(view.commit());
    assert_eq!(view.recall(&wanted).unwrap().notes.len(), 1);
    assert!(!has_copy(&db));
    assert!(db.notes.read(number(&db), view.commit(), &records).unwrap().is_some());
    assert!(has_copy(&db));

    // A purge while the other one reads: the copy goes away.
    start(view.commit());
    change(&db, owner, |w| w.purge("memories", 1)).unwrap();
    assert!(db.notes.read(number(&db), view.commit(), &records).unwrap().is_none());
    assert!(!has_copy(&db));
}

fn number(db: &Database) -> u32 {
    db.read().unwrap().catalog().memory().unwrap().number
}

#[test]
fn the_copy_has_a_limit() {
    let mut db = shop();
    for i in 0..40 {
        let new = plain(&format!("topic {i}"), &"soup desk office ".repeat(20));
        change(&db, (None, true), move |w| w.remember(&new, true)).unwrap();
    }
    let recall = |db: &Database| db.read().unwrap().recall(&ask("soup")).unwrap();
    let expected = recall(&db);
    recall(&db);
    let Some(Kept { all: All::Here(copy), .. }) = lock(&db.read().unwrap().kept.copy).take() else {
        panic!("there is no copy");
    };
    db.notes = Arc::new(Notes::new(copy.size() - 1));
    for _ in 0..3 {
        assert_eq!(recall(&db), expected);
        assert!(!has_copy(&db));
    }
    db.notes = Arc::new(Notes::new(copy.size()));
    recall(&db);
    assert_eq!(recall(&db), expected);
    assert!(has_copy(&db));
}
