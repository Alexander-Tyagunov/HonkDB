//! Runs any text as a query on a small database. After a line with `$`, it has the parameters as JSON.
#![no_main]

use std::sync::LazyLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, Field, History, Params, QueryOptions, Type, Value, Zone, stages};

static DB: LazyLock<Database> = LazyLock::new(|| {
    let path = std::env::temp_dir().join(format!("lobster-fuzz-query-{}", std::process::id()));
    let db = Database::create(&path).unwrap();
    // On Unix, an open file keeps its content without a name, and goes away with the process.
    let _ = std::fs::remove_file(&path);
    let mut writer = db.write().unwrap();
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
        ("k", "money EUR".parse().unwrap()),
        ("l", Type::Appointment),
    ];
    let fields = types.iter().map(|(name, ty)| {
        let field = Field::new(*name, ty.clone());
        // Half of the fields have an index, so the fuzzer finds the paths with and without one.
        if matches!(*name, "b" | "c" | "e" | "j") { field.indexed() } else { field }
    });
    let fields = fields.collect();
    writer.create_collection("t", fields).unwrap();
    let texts = ["9223372036854775807", "x é", "-0.000001", "9999-12-31", "1e308", "[1]", "1"];
    let more = ["2025-01-31T10:30:00Z", "true", "y", "12.5", "2027-05-03T09:00[Europe/Paris]"];
    for limit in 1..=texts.len() + more.len() {
        let values: Vec<Value<'_>> = (types.iter().zip(texts.iter().chain(&more)).enumerate())
            .map(|(i, ((_, ty), text))| match i < limit {
                true => Value::from_text(text, ty, Zone::UTC).unwrap(),
                false => Value::Null,
            })
            .collect();
        writer.insert("t", None, &values).unwrap();
    }
    writer.set_history(Some(History { days: None })).unwrap();
    writer.commit().unwrap();
    // Change 2 gives `as of change 1` something to do.
    let mut writer = db.write().unwrap();
    writer.update("t", 3, &[(1, Value::Null), (6, Value::Int(2))]).unwrap();
    writer.delete("t", 5).unwrap();
    writer.insert("t", None, &vec![Value::Null; types.len()]).unwrap();
    writer.commit().unwrap();
    db
});

fuzz_target!(|text: &str| {
    let (text, params) = text.split_once("\n$\n").unwrap_or((text, "{}"));
    // Zones with a clock change, an offset of 45 minutes, and a day that did not exist.
    let zones = ["UTC", "Europe/Berlin", "Asia/Kathmandu", "Pacific/Apia"];
    let zone = Zone::find(zones[text.len() % zones.len()]).unwrap();
    let params = serde_json::from_str(params)
        .ok()
        .and_then(|json| Params::from_json(&json, zone.clone()).ok());
    let options = QueryOptions {
        params: params.unwrap_or_default(),
        max_rows: 1000,
        max_memory: 64 << 20,
        timeout: Some(Duration::from_secs(5)),
        started: None,
        can_read_history: true,
        zone: Some(zone),
        cancel: None,
    };
    let _ = stages(text);
    if let Ok(result) = DB.query(text, &options) {
        result.into_json();
    }
});
