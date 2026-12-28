//! Sends each line as one step of a client that uses the memory. After each step, every client gets
//! exactly the notes that it may read, and the same ones from a copy of the file.
#![no_main]

#[path = "../../crates/test_dir.rs"]
mod test_dir;

use std::sync::LazyLock;

use honk_core::{
    Access, Database, Field, History, NewNote, NoteRight, QueryOptions, Recall, Recalled,
    RecordRef, Role, Sight, Type, Value,
};
use libfuzzer_sys::fuzz_target;
use test_dir::TestDir;

#[path = "../memory.rs"]
mod memory;

static DIR: LazyLock<TestDir> = LazyLock::new(|| TestDir::new("fuzz-notes"));

/// The name of a client, its role in the database, and if it is the owner.
type Client = (&'static str, Option<&'static str>, bool);

const CLIENTS: [Client; 6] = [
    ("owner", None, true),
    ("agent", None, false),
    ("shop", Some("sales"), false),
    ("other", Some("other"), false),
    ("guest", Some("guest"), false),
    APP,
];

/// The number of the collection with the orders. The role `guest` can read those with a total below 2.
const ORDERS: &str = "0/";

/// It can read and write all records, but it has no right to the notes.
const APP: Client = ("app", None, false);

/// The number of a collection that no client with a role can see.
const HIDDEN: i64 = 1;

fuzz_target!(|bytes: &[u8]| {
    let db = shop();
    for line in bytes.split(|byte| *byte == b'\n').filter(|line| line.len() > 2).take(40) {
        step(&db, line);
        let question = String::from_utf8_lossy(&line[2..]);
        CLIENTS.iter().for_each(|client| check(&db, *client, &question));
    }
    db.check().unwrap();
    // A program that has just started reads the file, and this one can have a copy in memory.
    let path = DIR.join("copy.honk");
    db.backup(&path).unwrap();
    let copy = Database::open(&path).unwrap();
    let question = String::from_utf8_lossy(bytes);
    for client in CLIENTS {
        for text in question.split(['\n', '|']).take(9) {
            let wanted = Recall { text: Some(cut(text)), limit: Some(50), ..Recall::default() };
            let found = |db: &Database| view(db, client).recall(&wanted).unwrap();
            assert_eq!(found(&db), found(&copy));
        }
    }
    drop(copy);
    std::fs::remove_file(path).unwrap();
});

fn shop() -> Database {
    let db = Database::create_in(Box::new(memory::Memory::default())).unwrap();
    let mut writer = db.write().unwrap();
    for name in ["orders", "salaries"] {
        writer.create_collection(name, vec![Field::new("total", Type::Int)]).unwrap();
    }
    for total in 0..4 {
        writer.insert("orders", None, &[Value::Int(total)]).unwrap();
    }
    writer.create_memory(None).unwrap();
    let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
    let roles = vec![
        role("sales", "read orders; write memories"),
        role("other", "read orders; write memories"),
        role("guest", "read orders where total < 2; read memories"),
    ];
    writer.set_roles(roles).unwrap();
    writer.set_history(Some(History { days: None })).unwrap();
    writer.commit().unwrap();
    db
}

/// Does what the first two bytes say, with the texts of the line. It can be an error.
fn step(db: &Database, line: &[u8]) {
    let (who, what) = (CLIENTS[usize::from(line[0]) % CLIENTS.len()], line[1]);
    let text = String::from_utf8_lossy(&line[2..]).into_owned();
    let id = u64::from(what >> 3) + 1;
    let _ = db.change(move |writer| {
        writer.sign(who.0, None);
        writer.limit_for(&sight(who))?;
        if !who.2 {
            writer.keep_roles();
        }
        match what % 8 {
            0 => writer.forget(id, None, who.2),
            1 if who.2 => writer.purge("memories", id),
            2 if who.2 => writer.undo(id).map(drop),
            3 if who.2 => writer.rename_collection("orders", "goods").map(drop),
            4 if who.2 => writer.rename_collection("goods", "orders").map(drop),
            5 if who.2 && what >> 6 == 3 => writer.delete("orders", id % 4 + 1),
            _ => writer.remember(&note(&text, what), who.2).map(drop),
        }
    });
}

fn note(text: &str, what: u8) -> NewNote {
    let mut parts = text.split('|').map(str::to_owned);
    let mut next = || parts.next().filter(|part| !part.is_empty());
    NewNote {
        topic: next().unwrap_or_default(),
        text: next().unwrap_or_else(|| "x".into()),
        also: next(),
        space: next(),
        about: match what >> 3 & 3 {
            0 => Some("orders".into()),
            1 => Some("salaries".into()),
            _ => None,
        },
        // The last bytes of the text select the records.
        record: text
            .bytes()
            .last()
            .filter(|byte| byte % 2 == 1)
            .map(|byte| u64::from(byte / 2 % 5)),
        cites: text
            .bytes()
            .rev()
            .skip(1)
            .take(2)
            .filter(|byte| byte % 3 == 0)
            .map(|byte| RecordRef { collection: "orders".into(), id: u64::from(byte / 3 % 5) })
            .collect(),
        pinned: (what & 32 != 0).then_some(true),
        replaces: (what & 192 != 0).then_some(u64::from(what >> 6)),
        ..NewNote::default()
    }
}

/// Compares the recalls of a client with the records that the owner reads with a query.
fn check(db: &Database, client: Client, question: &str) {
    let view = view(db, client);
    if client == APP {
        let found = view.recall(&Recall { limit: Some(50), ..Recall::default() }).unwrap();
        assert_eq!(found, Recalled::default());
        assert!(
            view.memory().is_none() && view.query("memories", &QueryOptions::default()).is_err()
        );
        for change in view.changes(None, 100).unwrap() {
            let records = format!("{:?}", view.changed_records(change.number, 9).unwrap());
            assert!(!records.contains("memories"), "{records}");
        }
        return;
    }
    let space = question.split('|').nth(3).filter(|space| !space.trim().is_empty());
    let wanted = Recall {
        space: space.map(str::to_owned),
        from_others: true,
        limit: Some(50),
        max_bytes: Some(32_000),
        ..Recall::default()
    };
    // The space can be too long.
    let Ok(all) = view.recall(&wanted) else { return };
    let owner = db.read().unwrap();
    let options = QueryOptions::default();
    let records =
        db.query("memories | select id, role, about, space, record", &options).unwrap().rows;
    let space = space.map(str::trim);
    let has_record = |row: &Vec<Value<'static>>| {
        let Value::Str(record) = &row[4] else { return true };
        let id: u64 = record.strip_prefix(ORDERS).unwrap().parse().unwrap();
        let name = if owner.catalog().collection("orders").is_ok() { "orders" } else { "goods" };
        let order = owner.get(name, id).unwrap();
        order.is_some_and(|order| {
            client.1 != Some("guest") || matches!(order.value("total").unwrap(), Value::Int(..2))
        })
    };
    let may_read = |row: &Vec<Value<'static>>| {
        let is_own = client.1.is_none_or(|role| {
            matches!(&row[1], Value::Str(by) if ["admin", "write", role].contains(&&**by))
                && row[2] != Value::Int(HIDDEN)
        });
        let is_here = match &row[3] {
            Value::Str(of) => Some(&**of) == space,
            _ => true,
        };
        is_own && is_here && has_record(row)
    };
    let ids: Vec<u64> = records
        .iter()
        .filter(|row| may_read(row))
        .map(|row| match row[0] {
            Value::Int(id) => u64::try_from(id).unwrap(),
            ref other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(all.notes.len() + all.more, ids.len(), "{client:?} {all:?} {records:?}");
    assert!(all.notes.iter().all(|note| ids.contains(&note.id)), "{client:?}");
    // A question finds a part of these notes, in one order each time.
    let wanted = Recall { text: Some(cut(question)), ..wanted };
    let found = view.recall(&wanted).unwrap();
    assert!(found.notes.iter().all(|note| ids.contains(&note.id)), "{client:?}");
    assert_eq!(found, view.recall(&wanted).unwrap());
}

fn view(db: &Database, client: Client) -> honk_core::Snapshot {
    db.read_for(&sight(client)).unwrap()
}

fn sight(client: Client) -> Sight {
    let (name, role, _) = client;
    let access = role.map(|role| Access { role: role.into(), user: name.into() });
    Sight { access, notes: if client == APP { NoteRight::None } else { NoteRight::Write } }
}

/// A question has a largest length.
fn cut(text: &str) -> String {
    text.chars().take(200).collect()
}
