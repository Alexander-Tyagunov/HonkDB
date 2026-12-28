//! The protection of the website content: no normal way to write reaches it.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use honk_core::{
    Access, CONTENT_BLOCKS, CONTENT_USES, Check, Database, Error, ErrorCode, Field, Protection,
    Result, Role, Trigger, Type, Value, Writer,
};

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

fn new(dir: &TestDir) -> Database {
    let db = Database::create_with_history(dir.join("a.honk")).unwrap();
    change(&db, |w| {
        let fields =
            || vec![Field::new("name", Type::String).indexed(), Field::new("n", Type::Int)];
        w.create_collection("normal", fields())?;
        w.create_content("blocks", fields(), Protection::Records)?;
        w.create_content("media", fields(), Protection::Schema)
    })
    .unwrap();
    db
}

fn change<T>(db: &Database, change: impl FnOnce(&mut Writer<'_>) -> Result<T>) -> Result<T> {
    let mut writer = db.write()?;
    let value = change(&mut writer)?;
    writer.commit()?;
    Ok(value)
}

fn values(name: &str) -> [Value<'_>; 2] {
    [Value::Str(name.into()), Value::Int(1)]
}

#[track_caller]
fn refused<T: std::fmt::Debug>(result: Result<T>) {
    let Err(Error::Input(error)) = result else { panic!("{result:?}") };
    assert!(error.message.contains("is a part of the website content"), "{error}");
    assert_eq!(error.code, ErrorCode::NotAllowed);
}

#[test]
fn only_the_operations_of_the_content_write_it() {
    let dir = TestDir::new("content");
    let db = new(&dir);
    let add =
        |w: &mut Writer<'_>| w.write_content("blocks", |w| w.insert("blocks", None, &values("a")));
    let id = change(&db, add).unwrap();
    change(&db, |w| w.insert("media", None, &values("m")).map(drop)).unwrap();
    change(&db, |w| w.insert("normal", None, &values("x")).map(drop)).unwrap();

    refused(change(&db, |w| w.insert("blocks", None, &values("b"))));
    refused(change(&db, |w| w.update("blocks", id, &[(1, Value::Int(2))])));
    refused(change(&db, |w| w.delete("blocks", id)));
    refused(change(&db, |w| w.purge("blocks", id)));
    // The permission is for one collection and ends with the operation.
    refused(change(&db, |w| w.write_content("media", |w| w.insert("blocks", None, &values("b")))));
    refused(change(&db, |w| {
        w.write_content("blocks", |w| w.insert("blocks", None, &values("b")))?;
        w.insert("blocks", None, &values("c"))
    }));
    refused(change(&db, |w| {
        let _ = w.write_content("blocks", |w| w.insert("nothing", None, &[]));
        w.insert("blocks", None, &values("c"))
    }));
    assert!(change(&db, |w| w.write_content("normal", |_| Ok(()))).is_err());

    // An undo would bring back a state that the rest of the content does not fit any more.
    let last = || db.read().unwrap().changes(None, 1).unwrap()[0].number;
    change(&db, |w| w.write_content("blocks", |w| w.update("blocks", id, &[(1, Value::Int(5))])))
        .unwrap();
    refused(change(&db, |w| w.undo(last())));

    // A trigger and a query of another collection.
    let trigger =
        Trigger { name: "t".into(), rule: "on insert do insert blocks { name: 'b' }".into() };
    change(&db, move |w| w.set_triggers("normal", vec![trigger.clone()])).unwrap();
    refused(change(&db, |w| w.insert("normal", None, &values("y"))));
    assert_eq!(
        db.read().unwrap().content_ids("blocks", "name", &Value::Str("a".into())).unwrap(),
        [id]
    );
    assert!(db.read().unwrap().content_ids("blocks", "n", &Value::Int(1)).is_err());
    db.check().unwrap();
}

#[test]
fn nobody_can_change_the_schema_of_the_content() {
    let dir = TestDir::new("content");
    let db = new(&dir);
    let check = || Check { condition: "n > 0".into(), message: None };
    for name in ["blocks", "media"] {
        refused(change(&db, |w| w.create_index(name, "n")));
        refused(change(&db, |w| w.rename_field(name, "n", "m").map(drop)));
        refused(change(&db, |w| w.rename_collection(name, "other").map(drop)));
        refused(change(&db, |w| w.set_checks(name, vec![check()])));
        refused(change(&db, |w| {
            w.set_triggers(
                name,
                vec![Trigger {
                    name: "t".into(),
                    rule: "on insert do delete normal where id = 1".into(),
                }],
            )
        }));
        refused(change(&db, |w| {
            w.add_fields(name, vec![Field::new("z", Type::Int)], &Default::default()).map(drop)
        }));
        refused(change(&db, |w| {
            w.create_collection("links", vec![Field::new("to", Type::Link(name.into()))])
        }));
    }
    let not_owner = change(&db, |w| {
        w.keep_roles();
        w.create_content("more", vec![Field::new("a", Type::Int)], Protection::Records)
    });
    assert!(not_owner.is_err());
    drop(db);
    let db = Database::open(dir.join("a.honk")).unwrap();
    assert!(db.read().unwrap().catalog().has_content());
}

#[test]
fn a_role_needs_the_right_to_all_records() {
    let dir = TestDir::new("content");
    let db = new(&dir);
    let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
    change(&db, |w| {
        w.set_roles(vec![
            role("editor", "read blocks; write blocks"),
            role("reader", "read blocks"),
            role("part", "read blocks where n = 1; write blocks where n = 1"),
            role("other", "read normal"),
        ])
    })
    .unwrap();
    let write = |role: &str| {
        let access = Access { role: role.into(), user: "u".into() };
        change(&db, |w| {
            w.limit_to(&access)?;
            // The client can change its own new record in the same request.
            let id = w.write_content("blocks", |w| w.insert("blocks", None, &values("a")))?;
            w.write_content("blocks", |w| w.update("blocks", id, &[(1, Value::Int(9))]))
        })
    };
    write("editor").unwrap();
    for role in ["reader", "part"] {
        assert!(write(role).unwrap_err().to_string().contains("cannot write all of blocks"));
    }
    assert!(write("other").unwrap_err().to_string().contains("unknown collection"));
    let read = |role: &str| {
        let access = Access { role: role.into(), user: "u".into() };
        db.read_as(Some(&access)).unwrap().content_ids("blocks", "name", &Value::Str("a".into()))
    };
    assert_eq!(read("reader").unwrap(), [1]);
    assert!(read("part").is_err() && read("other").is_err());
}

/// A client that writes blocks keeps the list of their files, and writes nothing else with this right.
#[test]
fn the_list_of_files_needs_the_right_to_all_blocks() {
    let dir = TestDir::new("content-uses");
    let db = new(&dir);
    let link = |name: &str, to: &str| Field::new(name, Type::Link(to.into()));
    change(&db, |w| {
        w.create_content(CONTENT_BLOCKS, vec![Field::new("n", Type::Int)], Protection::Records)?;
        let fields = vec![link("block", CONTENT_BLOCKS), link("media", "media")];
        w.create_content(CONTENT_USES, fields, Protection::Records)?;
        w.write_content(CONTENT_BLOCKS, |w| w.insert(CONTENT_BLOCKS, None, &[Value::Int(1)]))?;
        w.insert("media", None, &values("m"))?;
        let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
        w.set_roles(vec![
            role("all", "write content_blocks"),
            role("some", "write content_blocks where n = 1"),
            role("reader", "read content_blocks, content_uses"),
        ])
    })
    .unwrap();
    let try_as = |role: &str, gone: &[u64], new: &[u64]| {
        let mut writer = db.write()?;
        writer.limit_to(&Access { role: role.into(), user: "u".into() })?;
        writer.change_content_uses(1, gone, new)?;
        writer.commit()
    };
    for role in ["some", "reader"] {
        let Err(Error::Input(error)) = try_as(role, &[], &[1]) else { panic!("{role}") };
        assert_eq!(error.code, ErrorCode::NotAllowed);
    }
    try_as("all", &[], &[1]).unwrap();
    let Err(Error::Input(error)) = try_as("all", &[], &[7]) else { panic!("a broken link") };
    assert_eq!(error.code, ErrorCode::BrokenLink);
    try_as("all", &[1], &[]).unwrap();
    // The permission does not stay after the call.
    let mut writer = db.write().unwrap();
    writer.change_content_uses(1, &[], &[1]).unwrap();
    refused(writer.insert(CONTENT_USES, None, &[Value::Int(1), Value::Int(1)]));
}
