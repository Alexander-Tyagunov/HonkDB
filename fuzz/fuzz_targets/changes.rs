//! Sends each line as the changes of one request, to a new database. After it, there is no damage.
#![no_main]

use honk_core::{
    Access, Check, Computed, Database, Field, History, NoteRight, QueryOptions, Role, Schedule,
    Sight, Snapshot, Trigger, Type,
};
use libfuzzer_sys::fuzz_target;

#[path = "../../crates/honk-cli/src/changes.rs"]
mod changes;

#[path = "../../crates/honk-cli/src/history.rs"]
mod history;
#[path = "../../crates/honk-cli/src/values.rs"]
mod values;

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
        ("m", Type::File),
        ("n", Type::Appointment),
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
    let rules = [
        "on insert, update when a > 50 do insert u { a: a - 1, b: today() }",
        "on delete do update t where g = old.id set a = a + 1; delete u where a = old.a",
    ];
    let triggers = rules.map(|rule| Trigger { name: rule[3..6].into(), rule: rule.into() });
    writer.set_triggers("t", triggers.to_vec()).unwrap();
    let rule = "every 5 minutes do update t where a > 9 set a = a - 9; delete u where a = 3";
    writer.set_schedules(vec![Schedule { name: "s".into(), rule: rule.into() }]).unwrap();
    writer.set_roles(vec![role()]).unwrap();
    writer.set_history(Some(History { days: Some(30) })).unwrap();
    writer.commit().unwrap();
    let mut states = Vec::new();
    for (i, request) in requests.into_iter().enumerate() {
        let before = db.read().unwrap();
        let name = "fuzz".to_owned();
        let sight = Sight {
            access: access(i),
            notes: if i % 4 < 2 { NoteRight::Write } else { NoteRight::None },
        };
        let author = changes::Author {
            name,
            is_owner: true,
            can_set_rules: true,
            sight,
            stops: Vec::new(),
            has_rights: None,
        };
        if request.save(&db, author).is_err() {
            continue;
        }
        check_role(&db);
        // An undo gives back exactly the data from before.
        let after = db.read().unwrap();
        let last = after.changes(None, 1).unwrap_or_default();
        if let Some(last) = last.first() {
            let schema = after.catalog().clone();
            let then = schema.collections.iter().map(|c| rows(&after, &c.name, &c.fields, ""));
            let then: Vec<String> = then.map(Result::unwrap).collect();
            states.push((last.number, schema, then));
        }
        if let Some(last) = last.first()
            && before.changes(None, 1).unwrap_or_default().first() != Some(last)
        {
            let _ = db.dry_run(|_, writer| {
                writer.undo(last.number)?;
                // An undo does not change the schema, so a new computed field stays.
                let is_same = |name: &str| {
                    let old = before.catalog().collection(name).ok();
                    old.is_some() && old == after.catalog().collection(name).ok()
                };
                for (name, id) in ids(&before).into_iter().filter(|(name, _)| is_same(name)) {
                    assert_eq!(before.full_record(&name, id)?, writer.full_record(&name, id)?);
                }
                Ok(())
            });
        }
    }
    add_field(&db, bytes[0]);
    rename(&db, bytes[0]);
    db.check().unwrap();
    // Each record and its history are readable, also with its computed fields.
    let snapshot = db.read().unwrap();
    for collection in &snapshot.catalog().collections {
        snapshot.query(&collection.name, &QueryOptions::default()).unwrap();
    }
    // `as of` gives the same rows as a query at that time, except for the ones that are purged.
    for (number, schema, all) in states {
        let time = format!("as of change {number}");
        for (old, then) in schema.collections.iter().zip(all) {
            // A new field is behind the ones that were there, and each name can be another one now.
            let now = snapshot.catalog().same_collection(&schema, &old.name).unwrap();
            let Some(fields) = now.fields.get(..old.fields.len()) else { continue };
            if old.fields.iter().zip(fields).all(|(old, now)| is_same_field(old, now))
                && let Ok(now) = rows(&snapshot, &now.name, fields, &time)
            {
                assert!(now == then || now.contains("removed for ever"), "{now}\n{then}");
            }
        }
    }
    for change in snapshot.changes(None, 50).unwrap_or_default() {
        for record in snapshot.changed_records(change.number, 20).unwrap() {
            let lines = snapshot.record_history(&record.collection, record.id, 50).unwrap();
            assert!(lines.iter().any(|line| line.change.number == change.number));
        }
    }
});

/// Adds a field to both collections. The values that were there stay the same.
fn add_field(db: &Database, choice: u8) {
    let types = [
        ("int", "7"),
        ("string", "\"x\""),
        ("money EUR", "\"1.50\""),
        ("date", "\"today()\""),
        ("link t", "1"),
        ("choice [x, y]", "\"y\""),
        ("json", "null"),
    ];
    let (ty, value) = types[usize::from(choice) % types.len()];
    for name in ["t", "u"] {
        let mut field = Field::new("zz", ty.parse().unwrap());
        field.indexed |= choice & 64 != 0;
        field.required = choice & 32 != 0;
        let mut fill = serde_json::Map::new();
        if choice & 128 != 0 {
            fill.insert("zz".into(), serde_json::from_str(value).unwrap());
        }
        let before = db.read().unwrap();
        if db.change_alone(|writer| writer.add_fields(name, vec![field.clone()], &fill)).is_err() {
            continue;
        }
        let after = db.read().unwrap();
        let fields = &before.catalog().collection(name).unwrap().fields;
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        let query = format!("{name} | select id, {}", names.join(", "));
        let rows = |view: &Snapshot| {
            format!("{:?}", view.query(&query, &QueryOptions::default()).unwrap().rows)
        };
        assert_eq!(rows(&before), rows(&after), "{ty}");
    }
}

/// Renames a field and its collection. The owner and a client with the role see the same rows after it.
fn rename(db: &Database, choice: u8) {
    let before = db.read().unwrap();
    let role_before = db.read_as(access(1).as_ref());
    let old = &before.catalog().collections[usize::from(choice & 1)];
    let field = &old.fields[usize::from(choice >> 1) % old.fields.len()];
    let result = db.change_alone(|writer| {
        writer.rename_field(&old.name, &field.name, "yy")?;
        writer.rename_collection(&old.name, "ww")
    });
    // A request can have used one of the names, or the word has another meaning in a rule.
    if result.is_err() {
        return;
    }
    let after = db.read().unwrap();
    let new = after.catalog().same_collection(before.catalog(), &old.name).unwrap();
    assert_eq!(new.name, "ww");
    let of_old = |view: &Snapshot| rows(view, &old.name, &old.fields, "").ok();
    let of_new = |view: &Snapshot| rows(view, &new.name, &new.fields, "").ok();
    assert_eq!(of_old(&before), of_new(&after));
    if let Ok(role_before) = role_before {
        let role_after = db.read_as(access(1).as_ref()).unwrap();
        assert_eq!(of_old(&role_before), of_new(&role_after));
    }
}

/// Returns `true` when only names are different. Nothing but a rename changes the collection of a link.
fn is_same_field(old: &Field, now: &Field) -> bool {
    let mut now = now.clone();
    now.name.clone_from(&old.name);
    if matches!((&old.ty, &now.ty), (Type::Link(_), Type::Link(_))) {
        now.ty.clone_from(&old.ty);
    }
    if old.default_expression.is_some() && now.default_expression.is_some() {
        now.default_expression.clone_from(&old.default_expression);
    }
    *old == now
}

fn role() -> Role {
    Role { name: "some".into(), rule: "read u; write t where a = null or a < 50".into() }
}

/// Each second request comes from a client with the role.
fn access(i: usize) -> Option<Access> {
    (i % 2 == 1).then(|| Access { role: "some".into(), user: "fuzz".into() })
}

/// The client sees the same records as the owner with the condition of the role.
fn check_role(db: &Database) {
    let all = db.read().unwrap();
    if !all.catalog().roles.contains(&role()) {
        return;
    }
    let some = db.read_as(access(1).as_ref()).unwrap();
    for (query, same) in [
        ("t | select id, a, b", "t | where a = null or a < 50 | select id, a, b"),
        (
            "t | where g.b != null | agg count()",
            "t | where (a = null or a < 50) and (g.a = null or g.a < 50) and g.b != null | agg count()",
        ),
        ("u | select id, a", "u | select id, a"),
    ] {
        let rows = |view: &Snapshot, text| {
            view.query(text, &QueryOptions::default()).map(|result| format!("{:?}", result.rows))
        };
        // A change of the schema can remove a field.
        if let (Ok(some), Ok(same)) = (rows(&some, query), rows(&all, same)) {
            assert_eq!(some, same, "{query}");
        }
    }
}

/// These fields of all records, and the text about purged records. It has no names of the schema.
fn rows(
    snapshot: &Snapshot,
    collection: &str,
    fields: &[Field],
    time: &str,
) -> honk_core::Result<String> {
    let fields: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    let names = [&["id"], &fields[..]].concat().join(", ");
    let query = format!("{collection} {time} | select {names}");
    let mut result = snapshot.query(&query, &QueryOptions::default())?;
    for column in &mut result.columns {
        column.name.clear();
        // The type of a link has the name of its collection.
        column.ty = Type::Int;
    }
    let plan = std::mem::take(&mut result.stats.plan);
    result.stats.elapsed = std::time::Duration::ZERO;
    result.stats.plan = plan.split_once(", records").map_or(String::new(), |(_, rest)| rest.into());
    Ok(result.into_json())
}

/// The first records of each collection.
fn ids(snapshot: &Snapshot) -> Vec<(String, u64)> {
    let collections = snapshot.catalog().collections.iter();
    collections.flat_map(|c| (1..20).map(|id| (c.name.clone(), id))).collect()
}
