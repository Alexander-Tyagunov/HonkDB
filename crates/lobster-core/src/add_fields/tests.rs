#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

use serde_json::{Map, Value as Json, json};

use super::MAX_PART;
use crate::{Database, Error, Field, QueryOptions, Trigger, Type, Value, Writer, keys, record};

/// More records than one part of a fill.
const COUNT: usize = 3 * MAX_PART + 1;

fn items(name: &str) -> (std::path::PathBuf, Database) {
    let dir = std::env::temp_dir().join(format!("lobster-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Database::create(dir.join("a.lobster")).unwrap();
    db.change_alone(|w| {
        w.create_collection("items", vec![Field::new("n", Type::Int)])?;
        (0..COUNT).try_for_each(|n| w.insert("items", None, &[Value::Int(n as i64)]).map(drop))
    })
    .unwrap();
    (dir, db)
}

fn fill(value: &Json) -> Map<String, Json> {
    Map::from_iter([("a".to_owned(), value.clone())])
}

fn count(db: &Database, query: &str) -> usize {
    db.query(query, &QueryOptions::default()).unwrap().rows.len()
}

#[test]
fn a_fill_reaches_the_records_of_all_parts() {
    let (dir, db) = items("add-parts");
    let field = Field::new("a", Type::Int).indexed();
    let added =
        db.change_alone(|w| w.add_fields("items", vec![field.clone()], &fill(&json!(7)))).unwrap();
    assert_eq!(added.fields, [("a".to_owned(), COUNT as u64)]);
    assert_eq!(count(&db, "items | where a = 7"), COUNT);
    db.check().unwrap();
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Without this check, the value that nobody can see would become the value of the new field.
#[test]
fn a_record_with_too_many_values_stops_a_change_that_reads_it() {
    let (dir, db) = items("add-damage");
    let damage = |w: &mut Writer<'_>| {
        let mut wide = w.catalog.collections[0].clone();
        wide.fields.push(Field::new("hidden", Type::Int));
        let bytes = record::encode(&wide.fields, &[Value::Int(1), Value::Int(99)]);
        w.txn.put(&wide.records_tree(), &keys::record(40), &bytes)?;
        Ok(())
    };
    db.change_alone(damage).unwrap();
    assert!(db.check().is_err());
    for (is_indexed, value) in [(true, None), (false, Some(json!(7))), (true, Some(json!(7)))] {
        let mut field = Field::new("a", Type::Int);
        field.indexed = is_indexed;
        let fill = value.as_ref().map(fill).unwrap_or_default();
        let result = db.change_alone(|w| w.add_fields("items", vec![field.clone()], &fill));
        let Err(Error::Input(error)) = result else { panic!("{result:?}") };
        assert!(error.message.contains("the record 40 of items has more values"), "{error}");
        assert_eq!(db.read().unwrap().catalog().collections[0].fields.len(), 1);
    }
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file of an earlier version can have a name that is refused now.
#[test]
fn an_old_name_still_opens_and_can_change() {
    let (dir, db) = items("add-old-name");
    db.change_alone(|w| {
        w.catalog.collections[0].fields[0].name = "True".into();
        w.change_schema();
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = Database::open(dir.join("a.lobster")).unwrap();
    db.change_alone(|w| w.add_fields("items", vec![Field::new("a", Type::Int)], &Map::new()))
        .unwrap();
    db.change_alone(|w| w.update("items", 1, &[(0, Value::Int(5))])).unwrap();
    db.check().unwrap();
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_the_owner_sees_the_rule_that_stops_a_field() {
    let (dir, db) = items("add-hidden-rule");
    let rule = "on insert do delete items where has(parts)".to_owned();
    let trigger = Trigger { name: "secret_rule".into(), rule };
    db.change_alone(|w| {
        w.create_collection("parts", vec![Field::new("item", Type::Link("items".into()))])?;
        w.set_triggers("items", vec![trigger.clone()])
    })
    .unwrap();
    let second = || vec![Field::new("other", Type::Link("items".into()))];
    let error = |is_owner: bool| {
        let result = db.change_alone(|w| {
            if !is_owner {
                w.keep_roles();
            }
            w.add_fields("parts", second(), &Map::new())
        });
        result.unwrap_err().to_string()
    };
    assert!(error(true).contains("secret_rule"));
    let hidden = error(false);
    assert!(hidden.contains("a saved rule") && !hidden.contains("secret_rule"), "{hidden}");
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}
