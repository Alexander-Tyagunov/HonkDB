//! A file with one role that does not work and one that does. No function of the writer makes such a
//! file, but an earlier version or another program could.

use super::*;
use crate::repair::tests::save_catalog;
use crate::test_dir::TestDir;
use crate::{Check, Computed, Database, Error, Field, NoteRight, QueryOptions, Zone};

const GONE: &str = "read orders where secret_field = 1";

fn access(role: &str) -> Access {
    Access { role: role.into(), user: "anna".into() }
}

fn role(name: &str, rule: &str) -> Role {
    Role { name: name.into(), rule: rule.into() }
}

fn names(roles: &[BrokenRole]) -> Vec<&str> {
    roles.iter().map(|role| role.name.as_str()).collect()
}

fn input<T>(result: Result<T>) -> InputError {
    match result {
        Err(Error::Input(error)) => error,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("no error"),
    }
}

/// A pattern that this version refuses. The library of another version can accept its syntax.
const REFUSED: &str = r#"read orders where owner matches "(?x)a""#;

/// Two orders, and the role `broken` with this rule beside the role `good`.
fn shop(dir: &TestDir, rule: &str) -> Database {
    let db = Database::create(dir.join("a.lobster")).unwrap();
    db.change(|w| {
        let fields = vec![Field::new("owner", Type::String), Field::new("total", Type::Int)];
        w.create_collection("orders", fields)?;
        w.insert("orders", None, &[Value::Str("anna".into()), Value::Int(1)])?;
        w.insert("orders", None, &[Value::Str("bob".into()), Value::Int(2)])?;
        w.set_roles(vec![role("good", "write orders where owner = me()")])
    })
    .unwrap();
    let mut catalog = db.read().unwrap().catalog().clone();
    catalog.roles.insert(0, role("broken", rule));
    save_catalog(&db, &mut catalog);
    db
}

fn count(db: &Database, role: &str) -> usize {
    let snapshot = db.read_as(Some(&access(role))).unwrap();
    snapshot.query("orders", &QueryOptions::default()).unwrap().rows.len()
}

#[test]
fn a_broken_role_closes_only_its_own_clients() {
    let deep = format!("read orders where total{} > 0", " + 1".repeat(900));
    let rules = [
        GONE,
        "read nothing",
        "read orders where",
        "this is no rule",
        "read orders where total = \"x\"",
        "read orders, orders",
        REFUSED,
        &deep,
    ];
    let mut errors = Vec::new();
    for (i, rule) in rules.into_iter().enumerate() {
        let dir = TestDir::new(&format!("broken-role-{i}"));
        let db = shop(&dir, rule);
        // The file opens again, and the owner and the other clients see no difference.
        drop(db);
        let db = Database::open(dir.join("a.lobster")).unwrap();
        assert_eq!(db.check().unwrap().records, 2);
        db.backup(dir.join("copy.lobster")).unwrap();
        assert_eq!(db.query("orders", &QueryOptions::default()).unwrap().rows.len(), 2);
        assert_eq!(count(&db, "good"), 1);

        // The clients of this role get the same error at each door.
        let broken = access("broken");
        errors.push(input(db.read_as(Some(&broken))));
        errors.push(input(db.change(|w| w.limit_to(&access("broken")))));
        errors.push(input(
            db.dry_run_for(&Sight { access: Some(broken), notes: NoteRight::None }, |_, _| Ok(())),
        ));
        // A client of a role that is not there gets it too, so it does not learn which of both it is.
        let missing = access("missing");
        errors.push(input(db.read_as(Some(&missing))));
        errors.push(input(db.change(|w| w.limit_to(&access("missing")))));
        errors.push(input(
            db.dry_run_for(&Sight { access: Some(missing), notes: NoteRight::None }, |_, _| Ok(())),
        ));

        // The owner sees the name and the reason, and a client with a role sees neither.
        let snapshot = db.read().unwrap();
        let found = snapshot.catalog().broken_roles();
        assert_eq!(names(&found), ["broken"], "{rule}");
        assert!(found[0].reason.starts_with("the role 'broken': "), "{}", found[0].reason);
        let limited = db.read_as(Some(&access("good"))).unwrap();
        assert!(limited.catalog().broken_roles().is_empty());
    }
    assert!(errors.iter().all(|error| *error == errors[0]), "{errors:?}");
    assert_eq!(errors[0].code, ErrorCode::NotAllowed);
    let text = errors[0].to_string();
    assert!(!text.contains("secret_field") && !text.contains("orders"), "{text}");
}

#[test]
fn the_other_work_goes_on_beside_a_broken_role() {
    let dir = TestDir::new("broken-role-work");
    let db = shop(&dir, GONE);
    let renamed = db.change_alone(|w| {
        w.create_collection("log", vec![Field::new("n", Type::Int)])?;
        w.add_fields("orders", vec![Field::new("more", Type::Int)], &serde_json::Map::new())?;
        w.rename_field("orders", "more", "other")
    });
    // The owner learns that the text of this role is still the old one.
    assert_eq!(renamed.unwrap().roles_not_changed, ["broken"]);
    // What no rule of a role can use is not only for the owner.
    db.change_alone(|w| {
        w.keep_roles();
        w.create_index("orders", "total")?;
        let check = Check { condition: "total > 0".into(), message: None };
        w.set_checks("orders", vec![check])?;
        w.check_broken_roles()?;
        w.insert("log", None, &[Value::Int(1)]).map(drop)
    })
    .unwrap();
    let snapshot = db.read().unwrap();
    assert_eq!(snapshot.catalog().roles[0].rule, GONE);
    assert_eq!(names(&snapshot.catalog().broken_roles()), ["broken"]);
    let good = || vec!["good".to_owned()];
    assert_eq!(snapshot.catalog().roles_of("orders").unwrap(), (good(), good()));
    // The rule of the other role follows a rename.
    db.change_alone(|w| w.rename_collection("orders", "sales").map(drop)).unwrap();
    let roles = db.read().unwrap().catalog().roles.clone();
    assert_eq!(roles[0].rule, GONE);
    assert_eq!(roles[1].rule, "write sales where owner = me()");
    input(db.read_as(Some(&access("broken"))));
}

#[test]
fn only_the_owner_makes_a_broken_role_work() {
    let dir = TestDir::new("broken-role-correct");
    let db = shop(&dir, GONE);
    type Change<'a> = &'a dyn Fn(&mut Writer<'_>, &str) -> Result<()>;
    let changes: [Change<'_>; 3] = [
        &|w, name| {
            let fields = vec![Field::new(name, Type::Int)];
            w.add_fields("orders", fields, &serde_json::Map::new()).map(drop)
        },
        &|w, name| w.rename_field("orders", "total", name).map(drop),
        &|w, name| {
            let one = Computed { name: name.into(), expression: "total".into() };
            w.set_computed("orders", vec![one])
        },
    ];
    let mut errors = Vec::new();
    for (i, change) in changes.into_iter().enumerate() {
        // A client that tries names gets the same error for the right one and for each other one, also
        // when it asks before the end.
        for name in ["secret_field", "another_name"] {
            for asks_early in [true, false] {
                errors.push(input(db.dry_run(|_, w| {
                    w.keep_roles();
                    change(w, name)?;
                    if asks_early { w.check_broken_roles() } else { Ok(()) }
                })));
            }
        }
        // The owner can do it, and the dry run tells it.
        for (name, expected) in [("secret_field", &["broken"][..]), ("another_name", &[][..])] {
            let roles = db.dry_run(|_, w| {
                change(w, name)?;
                w.changed_roles()
            });
            assert_eq!(roles.unwrap(), expected, "{i}");
        }
    }
    errors.push(input(db.change_alone(|w| {
        w.keep_roles();
        w.create_collection("nothing", vec![Field::new("n", Type::Int)])
    })));
    errors.push(input(db.change_alone(|w| {
        w.keep_roles();
        w.set_zone(Zone::find("Europe/Berlin")?)
    })));
    assert!(errors.iter().all(|error| *error == errors[0]), "{errors:?}");
    assert_eq!(errors[0].code, ErrorCode::OwnerOnly);
    let text = errors[0].to_string();
    assert!(text.contains("a saved rule") && !text.contains("broken"), "{text}");
    // A rename that makes the role work changes its meaning, so it is not one of the others.
    let renamed = db.dry_run(|_, w| w.rename_field("orders", "total", "secret_field"));
    assert!(renamed.unwrap().roles_not_changed.is_empty());

    // One of the roles can change while the other one stays broken.
    let good = role("good", "read orders");
    db.change(|w| w.set_roles(vec![role("broken", GONE), role("good", "read orders")])).unwrap();
    assert_eq!(count(&db, "good"), 2);
    // A new rule must work.
    let wrong = "read orders where also_gone = 1";
    let error = input(db.change_alone(|w| w.set_roles(vec![role("broken", wrong)])));
    assert!(error.message.contains("the role 'broken'"), "{error}");
    input(db.change(|w| w.set_roles(vec![role("broken", GONE), role("third", GONE)])));

    let right = role("broken", "read orders where total = 1");
    db.change_alone(|w| w.set_roles(vec![right.clone(), good.clone()])).unwrap();
    assert_eq!(count(&db, "broken"), 1);
    assert!(db.read().unwrap().catalog().broken_roles().is_empty());
    db.change_alone(|w| w.set_roles(vec![good.clone()])).unwrap();
    assert_eq!(input(db.read_as(Some(&access("broken")))), no_rights());
}

/// Such a role can never work again without a new rule, but its names can be of any field.
#[test]
fn a_role_with_a_refused_pattern_is_like_any_other_broken_role() {
    let dir = TestDir::new("broken-role-pattern");
    let db = shop(&dir, REFUSED);
    let add = |w: &mut Writer<'_>| {
        w.add_fields("orders", vec![Field::new("more", Type::Int)], &serde_json::Map::new())
    };
    let rename = |w: &mut Writer<'_>| w.rename_field("orders", "total", "sum");
    let computed = |w: &mut Writer<'_>| {
        w.set_computed("orders", vec![Computed { name: "c".into(), expression: "total".into() }])
    };
    let create = |w: &mut Writer<'_>| w.create_collection("b", vec![Field::new("n", Type::Int)]);
    type Change<'a> = &'a dyn Fn(&mut Writer<'_>) -> Result<()>;
    let changes: [Change<'_>; 4] =
        [&|w| add(w).map(drop), &|w| rename(w).map(drop), &computed, &create];
    for (i, change) in changes.into_iter().enumerate() {
        let error = input(db.change_alone(|w| {
            w.keep_roles();
            change(w)
        }));
        assert_eq!(error.code, ErrorCode::OwnerOnly, "{i}: {error}");
        assert!(!error.to_string().contains("broken"), "{i}: {error}");
        // The owner can, and the role stays broken.
        let changed = db.dry_run(|_, w| {
            change(w)?;
            w.changed_roles()
        });
        assert!(changed.unwrap().is_empty(), "{i}");
    }
    // A write of a record is not a change of the schema.
    db.change_alone(|w| {
        w.keep_roles();
        w.insert("orders", None, &[Value::Str("anna".into()), Value::Int(3)]).map(drop)
    })
    .unwrap();
}

/// Before a change and in it, the owner gets the same list, with what the role can then use.
#[test]
fn the_owner_learns_which_role_a_change_makes_work() {
    let dir = TestDir::new("broken-role-changes");
    let rule = "read orders where secret_field = 1; write goods";
    let db = shop(&dir, rule);
    let before = db.read().unwrap().catalog().clone();
    let field = |name: &str| vec![Field::new(name, Type::Int)];
    // Each of both is not enough.
    let goods = before.with_fields("goods", &field("n"));
    assert!(before.roles_changed(&goods).is_empty());
    assert!(before.roles_changed(&before.with_fields("orders", &field("secret_field"))).is_empty());
    let after = goods.with_fields("orders", &field("secret_field"));
    let expected = RoleChange {
        name: "broken".into(),
        works: true,
        reads: vec!["orders".into(), "goods".into()],
        writes: vec!["goods".into()],
    };
    assert_eq!(before.roles_changed(&after), std::slice::from_ref(&expected));
    let text = expected.to_string();
    assert!(text.contains("read: orders, goods. It can write: goods"), "{text}");
    // The opposite direction, and a role with a new rule.
    let back = after.roles_changed(&before);
    assert!(back.len() == 1 && back[0].name == "broken" && !back[0].works, "{back:?}");
    assert!(back[0].reads.is_empty() && back[0].writes.is_empty(), "{back:?}");
    let mut other = after.clone();
    other.roles[0].rule = "read orders, goods".into();
    assert!(before.roles_changed(&other).is_empty());
    // A field that is there stays.
    let same = before.with_fields("orders", &[Field::new("total", Type::String)]);
    assert_eq!(same, before);

    let found = db.dry_run(|_, w| {
        w.create_collection("goods", field("n"))?;
        assert!(w.roles_changed()?.is_empty());
        w.rename_field("orders", "total", "secret_field")?;
        let found = w.roles_changed()?;
        // Now the rule gets a new text, but it is still the role that did not work before.
        w.rename_collection("goods", "things")?;
        assert_eq!(w.roles_changed()?[0].writes, ["things"]);
        assert_eq!(w.changed_roles()?, ["broken"]);
        Ok(found)
    });
    assert_eq!(found.unwrap(), [expected]);
    // Another client gets nothing, also when it can change records.
    let records = db.dry_run(|_, w| {
        w.keep_roles();
        w.insert("orders", None, &[Value::Str("anna".into()), Value::Int(3)])?;
        w.roles_changed()
    });
    assert!(records.unwrap().is_empty());
}

#[test]
fn the_owner_can_remove_a_broken_role() {
    let dir = TestDir::new("broken-role-remove");
    let db = shop(&dir, GONE);
    db.change(|w| w.set_roles(vec![role("good", "write orders where owner = me()")])).unwrap();
    assert!(db.read().unwrap().catalog().broken_roles().is_empty());
    assert_eq!(count(&db, "good"), 1);
}
