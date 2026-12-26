//! Opens the files that release 0.1.0 and later versions wrote, with each feature of the format.
//! Never replace a file in `tests/files`: add a new one when the format gets a new feature.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[path = "../../test_dir.rs"]
mod test_dir;

use std::fs;
use std::path::{Path, PathBuf};

use lobster_core::{
    Access, Check, Database, Field, History, QueryOptions, Role, Schedule, Secret, Timestamp,
    Trigger, Writer, Zone,
};
use serde_json::{Value as Json, json};
use test_dir::TestDir;

const PLAIN: &str = "release-0.1.0.lobster";
const FEATURES: [&str; 15] = [
    "appointments",
    "checks",
    "choices",
    "compact_indexes",
    "computed",
    "default_expressions",
    "files",
    "history",
    "money",
    "roles",
    "rules",
    "schedules",
    "time_zone",
    "unique_together",
    "triggers",
];
const ENCRYPTED: &str = "release-0.1.0-encrypted.lobster";
/// A later version made this one. It has a pattern in each kind of rule.
const PATTERNS: &str = "patterns.lobster";

fn password() -> Secret {
    Secret::Password("only for this test".to_owned().into())
}

fn fields(fields: Json) -> Vec<Field> {
    serde_json::from_value(fields).unwrap()
}

fn insert(writer: &mut Writer<'_>, collection: &str, record: &Json) {
    writer.insert_json(collection, record.as_object().unwrap()).unwrap();
}

fn fill(db: &Database) {
    db.change(|w| {
        w.set_zone(Zone::find("Europe/Berlin").unwrap())?;
        w.set_history(Some(History { days: None }))?;
        w.create_collection(
            "customers",
            fields(json!([
                { "name": "name", "type": "string", "required": true, "unique": true },
                { "name": "plan", "type": "choice [free, pro]", "default": "free" },
            ])),
        )?;
        w.create_collection(
            "bills",
            fields(json!([
                { "name": "number", "type": "string", "auto": "INV-{0000}" },
                { "name": "customer", "type": "link customers" },
                { "name": "total", "type": "money EUR", "indexed": true },
                { "name": "issued", "type": "date" },
                { "name": "due", "type": "date", "default_expression": "issued + 14" },
                { "name": "meeting", "type": "appointment" },
                { "name": "scan", "type": "file" },
                { "name": "month", "type": "int" },
                { "name": "owner", "type": "string" },
            ])),
        )?;
        w.create_collection("log", fields(json!([{ "name": "text", "type": "string" }])))?;
        let check = Check { condition: "total >= 0".into(), message: Some("negative".into()) };
        w.set_checks("bills", vec![check])?;
        w.set_computed("bills", serde_json::from_value(
            json!([{ "name": "with_tax", "expression": "total * 1.19" }]),
        ).unwrap())?;
        w.set_unique_together("bills", vec![vec!["customer".into(), "month".into()]])?;
        w.set_triggers("bills", vec![Trigger {
            name: "note".into(),
            rule: "on insert do insert log { text: number }".into(),
        }])?;
        w.set_schedules(vec![Schedule {
            name: "clean".into(),
            rule: "every day at 09:00 do delete log where text = \"old\"".into(),
        }])?;
        w.set_roles(vec![Role {
            name: "sales".into(),
            rule: "read customers; write bills where owner = me()".into(),
        }])?;
        insert(w, "customers", &json!({ "name": "Chloé Šimić" }));
        insert(w, "customers", &json!({ "name": "Ada", "plan": "pro" }));
        for n in 1..=300 {
            insert(w, "bills", &json!({
                "customer": n % 2 + 1, "total": f64::from(n) / 4.0, "issued": "2026-12-01", "month": n,
                "meeting": "2027-03-01T09:30[Europe/Paris]", "owner": "ada",
                "scan": { "name": "a.txt", "text": "long text ".repeat(if n == 1 { 900 } else { 1 }) },
            }));
        }
        Ok(())
    })
    .unwrap();
    db.change(|w| w.update_json("bills", 7, json!({ "total": 1000 }).as_object().unwrap()))
        .unwrap();
}

/// Writes the files again, to `target/tmp`. Only for a new feature, and then with a new name.
#[test]
#[ignore = "it makes the files for the other tests"]
fn make_the_files() {
    for (name, secret) in [(PLAIN, None), (ENCRYPTED, Some(password()))] {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_file(&path);
        fill(&Database::create_as(&path, secret.as_ref()).unwrap());
    }
}

fn fill_patterns(db: &Database) {
    db.change(|w| {
        let german = r#"code matches "DE-\d+""#;
        w.create_collection(
            "parts",
            fields(json!([
                { "name": "code", "type": "string" },
                { "name": "german", "type": "bool", "default_expression": german },
            ])),
        )?;
        w.create_collection("log", fields(json!([{ "name": "text", "type": "string" }])))?;
        let condition = r#"code matches "[A-Z]{2}-\d+""#.into();
        w.set_checks("parts", vec![Check { condition, message: Some("such as DE-1".into()) }])?;
        w.set_computed(
            "parts",
            serde_json::from_value(
                json!([{ "name": "short", "expression": r#"code matches ".{4}""# }]),
            )
            .unwrap(),
        )?;
        w.set_triggers(
            "parts",
            vec![Trigger {
                name: "note".into(),
                rule: r#"on insert when code matches "FR-.*" do insert log { text: code }"#.into(),
            }],
        )?;
        w.set_schedules(vec![Schedule {
            name: "clean".into(),
            rule: r#"every day at 09:00 do delete log where text matches "old.*""#.into(),
        }])?;
        w.set_roles(vec![Role {
            name: "german".into(),
            rule: r#"read parts where code matches "DE-.*""#.into(),
        }])?;
        insert(w, "parts", &json!({ "code": "DE-1" }));
        insert(w, "parts", &json!({ "code": "FR-22" }));
        Ok(())
    })
    .unwrap();
}

/// Writes the file with patterns to `target/tmp`. Copy it to `tests/files` one time only.
#[test]
#[ignore = "it makes the file for the other test"]
fn make_the_file_with_patterns() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(PATTERNS);
    let _ = fs::remove_file(&path);
    fill_patterns(&Database::create(&path).unwrap());
}

fn old_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name)
}

fn look(name: &str, secret: Option<&Secret>) {
    let dir = TestDir::new("old-features");
    let path = &dir.join(name);
    fs::copy(old_file(name), path).unwrap();
    let open = || Database::open_as(path, secret, 1 << 20).unwrap();
    let db = open();
    let rows = |query: &str| {
        let rows = db.query(query, &QueryOptions::default()).unwrap().rows;
        rows.iter()
            .map(|row| row.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows("bills | where total > 74 | sort -total | select number, customer.name, due, total"),
        [
            "INV-0007 Ada 2026-12-15 1000",
            "INV-0300 Chloé Šimić 2026-12-15 75",
            "INV-0299 Ada 2026-12-15 74.75",
            "INV-0298 Chloé Šimić 2026-12-15 74.5",
            "INV-0297 Ada 2026-12-15 74.25",
        ]
    );
    assert_eq!(
        rows("bills | where id = 4 | select with_tax, meeting"),
        ["1.19 2027-03-01T09:30:00[Europe/Paris]"]
    );
    assert_eq!(rows("customers | where plan = \"free\" | select name"), ["Chloé Šimić"]);
    assert_eq!(rows("log | agg count()"), ["300"]);
    let snapshot = db.read().unwrap();
    assert_eq!(snapshot.changes(None, 10).unwrap().len(), 2);
    let file = snapshot.file("bills", 1, "scan").unwrap();
    assert_eq!(snapshot.content(&file).unwrap().len(), 9000);
    assert_eq!(snapshot.catalog().zone().unwrap().name(), "Europe/Berlin");
    assert_eq!(snapshot.schedules(Timestamp::now()).unwrap().len(), 1);
    drop(snapshot);
    db.check().unwrap();

    // All rules still work, and an undo gives the earlier value.
    let refused = |record: Json| {
        db.change(move |w| w.insert_json("bills", record.as_object().unwrap())).unwrap_err()
    };
    assert!(refused(json!({ "total": -1 })).to_string().contains("negative"));
    assert!(
        refused(json!({ "total": 1, "customer": 2, "month": 1 })).to_string().contains("month")
    );
    db.change(|w| w.undo(2)).unwrap();
    assert_eq!(rows("bills | where id = 7 | select total"), ["1.75"]);
    db.check().unwrap();
    drop(db);
    assert!(open().read().unwrap().get("bills", 7).unwrap().is_some());
}

#[test]
fn a_file_of_release_0_1_0_keeps_all_its_features() {
    // The first page has the names of the features that a program must know.
    let file = fs::read(old_file(PLAIN)).unwrap();
    let start = String::from_utf8_lossy(&file[..8192]).into_owned();
    for feature in FEATURES {
        assert!(start.contains(feature), "{feature} is not in the file");
    }
    look(PLAIN, None);
}

#[test]
fn an_encrypted_file_of_release_0_1_0_opens() {
    look(ENCRYPTED, Some(&password()));
}

#[test]
fn a_file_with_patterns_keeps_its_rules() {
    let bytes = fs::read(old_file(PATTERNS)).unwrap();
    // An older program must refuse the file.
    assert!(String::from_utf8_lossy(&bytes[..8192]).contains("patterns"));
    let dir = TestDir::new("old-patterns");
    let path = &dir.join(PATTERNS);
    fs::write(path, bytes).unwrap();
    let db = Database::open(path).unwrap();
    let access = Access { role: "german".into(), user: "me".into() };
    let rows = |query: &str, access: Option<&Access>| {
        let view = db.read_as(access).unwrap();
        let rows = view.query(query, &QueryOptions::default()).unwrap().rows;
        rows.iter()
            .map(|row| row.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    let parts = "parts | select code, german, short";
    assert_eq!(rows(parts, None), ["DE-1 true true", "FR-22 false false"]);
    assert_eq!(rows(parts, Some(&access)), ["DE-1 true true"]);
    assert_eq!(rows("log | select text", None), ["FR-22"]);
    assert_eq!(db.read().unwrap().schedules(Timestamp::now()).unwrap().len(), 1);
    db.check().unwrap();

    let add = |code: &str| {
        let record = json!({ "code": code });
        db.change(move |w| w.insert_json("parts", record.as_object().unwrap()))
    };
    assert!(add("de-1").unwrap_err().to_string().contains("such as DE-1"));
    add("FR-3").unwrap();
    assert_eq!(rows("log | select text", None), ["FR-22", "FR-3"]);
    db.check().unwrap();
}
