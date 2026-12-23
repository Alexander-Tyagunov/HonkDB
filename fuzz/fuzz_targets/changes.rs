//! Sends each line as the changes of one request, to a new database. After it, there is no damage.
#![no_main]

use libfuzzer_sys::fuzz_target;
use lobster_core::{Check, Computed, Database, Field, QueryOptions, Type};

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
    writer.commit().unwrap();
    for request in requests {
        let _ = request.save(&db, changes::Author { name: "fuzz".to_owned(), is_owner: true });
    }
    db.check().unwrap();
    // Each record is readable, also with its computed fields.
    let snapshot = db.read().unwrap();
    for collection in &snapshot.catalog().collections {
        snapshot.query(&collection.name, &QueryOptions::default()).unwrap();
    }
});
