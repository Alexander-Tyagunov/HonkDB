//! An import into a collection that has defaults and a time zone.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_core::{Database, Field, QueryOptions, Type, Zone};
use lobster_import::{Plan, Source};

#[test]
fn each_row_gets_its_own_calculated_default() {
    let dir = std::env::temp_dir().join(format!("lobster-import-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("bills.csv");
    std::fs::write(&file, "issued,sent\n2026-01-01,2026-01-02T00:30\n,\n2026-03-01,\n").unwrap();
    let db = Database::create(dir.join("test.lobster")).unwrap();
    db.change(|writer| {
        writer.set_zone(Zone::find("Europe/Berlin")?)?;
        let fields = vec![
            Field::new("issued", Type::Date),
            Field::new("sent", Type::Timestamp),
            Field::new("due", Type::Date).default_expression("issued + 14"),
        ];
        writer.create_collection("bills", fields)
    })
    .unwrap();
    let source = Source::read(&file).unwrap();
    let plan = Plan::new(&source, "bills", db.read().unwrap().catalog());
    assert_eq!(plan.run(&db, &source, |_| true).unwrap(), 3);
    let json = db.query("bills | select due, sent", &QueryOptions::default()).unwrap().into_json();
    let rows = r#"[["2026-01-15","2026-01-01T23:30:00Z"],[null,null],["2026-03-15",null]]"#;
    assert!(json.contains(rows), "{json}");
    std::fs::remove_dir_all(&dir).unwrap();
}
