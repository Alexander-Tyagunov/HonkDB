//! A file with one role that does not work and one that does. No function of the writer makes such a
//! file, but an earlier version or another program could.

use super::*;
use crate::repair::tests::save_catalog;
use crate::test_dir::TestDir;
use crate::{Computed, Database, Error, Field, QueryOptions};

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
    let rules = [
        GONE,
        "read nothing",
        "read orders where",
        "this is no rule",
        "read orders where total = \"x\"",
        "read orders, orders",
        &format!("read orders where total{} > 0", " + 1".repeat(900)),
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
        errors.push(input(db.dry_run_as(Some(&broken), |_, _| Ok(()))));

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
    for is_owner in [true, false] {
        let end = if is_owner { "a" } else { "b" };
        db.change_alone(|w| {
            if !is_owner {
                w.keep_roles();
            }
            w.create_collection(&format!("log_{end}"), vec![Field::new("n", Type::Int)])?;
            let more = vec![Field::new(&format!("more_{end}"), Type::Int)];
            w.add_fields("orders", more, &serde_json::Map::new())?;
            w.rename_field("orders", &format!("more_{end}"), &format!("other_{end}")).map(drop)
        })
        .unwrap();
    }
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
    type Change<'a> = &'a dyn Fn(&mut Writer<'_>) -> Result<()>;
    let changes: [Change<'_>; 3] = [
        &|w| {
            let fields = vec![Field::new("secret_field", Type::Int)];
            w.add_fields("orders", fields, &serde_json::Map::new()).map(drop)
        },
        &|w| w.rename_field("orders", "total", "secret_field").map(drop),
        &|w| {
            let one = Computed { name: "secret_field".into(), expression: "total".into() };
            w.set_computed("orders", vec![one])
        },
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let error = input(db.dry_run(|_, w| {
            w.keep_roles();
            change(w)
        }));
        assert_eq!(error.code, ErrorCode::OwnerOnly, "{i}");
        let text = error.to_string();
        assert!(text.contains("a saved rule") && !text.contains("broken"), "{i}: {text}");
        // The owner can do it, and the dry run tells it.
        let roles = db.dry_run(|_, w| {
            change(w)?;
            w.changed_roles()
        });
        assert_eq!(roles.unwrap(), ["broken"], "{i}");
    }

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
    assert!(input(db.read_as(Some(&access("broken")))).message.contains("no role"));
}

#[test]
fn the_owner_can_remove_a_broken_role() {
    let dir = TestDir::new("broken-role-remove");
    let db = shop(&dir, GONE);
    db.change(|w| w.set_roles(vec![role("good", "write orders where owner = me()")])).unwrap();
    assert!(db.read().unwrap().catalog().broken_roles().is_empty());
    assert_eq!(count(&db, "good"), 1);
}
