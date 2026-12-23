//! Sends each line as the changes of one request, to a new database. After it, there is no damage.
#![no_main]

use libfuzzer_sys::fuzz_target;
use lobster_core::{Check, Computed, Database, Field, History, QueryOptions, Snapshot, Type};

#[path = "../../crates/lobster-cli/src/changes.rs"]
mod changes;

#[path = "../../crates/lobster-cli/src/history.rs"]
mod history;

#[path = "../memory.rs"]
mod memory;

fuzz_target!(|bytes: &[u8]| {
    let lines = bytes.split(|byte| *byte == b'\n');
    let requests: Vec<changes::Changes> =
        lines.filter_map(|line| serde_json::from_slice(line).ok()).collect();
    if requests.is_empty() {
        return;
    }
    let db = Database::create_in(Box::new(memory::Memory::default())).unwrap();
    let types = [
        ("a", Type::Int),
        ("b", Type::String),
        ("c", Type::Decimal),
        ("d", Type::Date),
        ("e", Type::Float),
        ("f", Type::Json),
        ("g", Type::Link("t".into())),
        ("h", Type::Timestamp),
        ("i", Type::Bool),
        ("j", "choice [x, y, z]".parse().unwrap()),
        ("k", Type::String),
        ("l", "money EUR".parse().unwrap()),
    ];
    let mut writer = db.write().unwrap();
    let fields = types.iter().map(|(name, ty)| Field::new(*name, ty.clone())).collect();
    writer.create_collection("t", fields).unwrap();
    writer.create_index("t", "b").unwrap();
    writer.create_index("t", "c").unwrap();
    writer.create_index("t", "g").unwrap();
    writer.create_index("t", "j").unwrap();
    writer.set_numbers("t", "k", Some("{year}/{00}")).unwrap();
    let fields = vec![Field::new("a", Type::Int).unique(), Field::new("b", Type::Date).required()];
    writer.create_collection("u", fields).unwrap();
    let checks = ["a = null or a < 100", "b >= \"2000-01-01\""];
    let check = |text: &str| Check { condition: text.to_owned(), message: None };
    writer.set_checks("u", checks.map(check).to_vec()).unwrap();
    writer.set_unique_together("t", vec![vec!["d".into(), "j".into()]]).unwrap();
    let twice = Computed { name: "twice".into(), expression: "a * 2".into() };
    writer.set_computed("u", vec![twice]).unwrap();
    writer.set_history(Some(History { days: Some(30) })).unwrap();
    writer.commit().unwrap();
    for request in requests {
        let before = db.read().unwrap();
        let author = changes::Author { name: "fuzz".to_owned(), is_owner: true };
        if request.save(&db, author).is_err() {
            continue;
        }
        // An undo gives back exactly the data from before.
        let last = db.read().unwrap().changes(None, 1).unwrap_or_default();
        if let Some(last) = last.first()
            && before.changes(None, 1).unwrap_or_default().first() != Some(last)
        {
            let _ = db.dry_run(|_, writer| {
                writer.undo(last.number)?;
                for (name, id) in ids(&before) {
                    assert_eq!(before.full_record(&name, id)?, writer.full_record(&name, id)?);
                }
                Ok(())
            });
        }
    }
    db.check().unwrap();
    // Each record and its history are readable, also with its computed fields.
    let snapshot = db.read().unwrap();
    for collection in &snapshot.catalog().collections {
        snapshot.query(&collection.name, &QueryOptions::default()).unwrap();
    }
    for change in snapshot.changes(None, 50).unwrap_or_default() {
        for record in snapshot.changed_records(change.number, 20).unwrap() {
            let lines = snapshot.record_history(&record.collection, record.id, 50).unwrap();
            assert!(lines.iter().any(|line| line.change.number == change.number));
        }
    }
});

/// The first records of each collection.
fn ids(snapshot: &Snapshot) -> Vec<(String, u64)> {
    let collections = snapshot.catalog().collections.iter();
    collections.flat_map(|c| (1..20).map(|id| (c.name.clone(), id))).collect()
}
