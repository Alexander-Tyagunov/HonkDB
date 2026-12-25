//! Other names for fields and collections: all else stays the same.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;
#[path = "common/journal.rs"]
mod journal;

use std::fs;
use std::path::Path;

use common::TestDb;
use lobster_core::{
    Access, Check, Computed, Database, Error, ErrorCode, Field, History, QueryOptions, Renamed,
    Replace, Result, Role, Schedule, Timestamp, Trigger, Type, Value, Writer, Zone,
};
use serde_json::{Map, Value as Json, json};

const TRIGGER: &str = "on update when total > 100 do insert log { text: phone }; \
                       update customers where id = new.customer set phone = new.phone";
const ACTION: &str = "every day at 09:00 do update customers where has(orders) set vip = true";
const ROLE: &str = "read customers where phone != \"phone\"; write orders where total < 1000";

/// The names of the shop, before or after all renames.
struct Names {
    customers: &'static str,
    phone: &'static str,
    orders: &'static str,
    customer: &'static str,
    total: &'static str,
    double: &'static str,
}

const OLD: Names = Names {
    customers: "customers",
    phone: "phone",
    orders: "orders",
    customer: "customer",
    total: "total",
    double: "double",
};
const NEW: Names = Names {
    customers: "clients",
    phone: "mobile",
    orders: "sales",
    customer: "buyer",
    total: "amount",
    double: "twice",
};

fn object(value: Json) -> Map<String, Json> {
    let Json::Object(object) = value else { panic!("not an object") };
    object
}

fn field(name: &str, ty: &str) -> Field {
    Field::new(name, ty.parse().unwrap())
}

fn input<T>(result: Result<T>) -> (ErrorCode, String) {
    match result {
        Err(Error::Input(error)) => (error.code, error.to_string()),
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("no error"),
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn role(rule: &str) -> Role {
    Role { name: "staff".into(), rule: rule.into() }
}

fn staff() -> Access {
    Access { role: "staff".into(), user: "anna".into() }
}

fn last(test: &TestDb) -> u64 {
    test.db.read().unwrap().changes(None, 1).unwrap()[0].number
}

/// Customers and orders with a name in each kind of rule.
fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change_alone(|w| {
            w.set_history(Some(History { days: None }))?;
            let customers = vec![field("name", "string"), field("phone", "string").indexed()];
            w.create_collection("customers", customers)?;
            w.add_fields("customers", vec![field("vip", "bool")], &Map::new())?;
            w.create_collection("log", vec![field("text", "string")])?;
            let mut next = field("next", "int");
            next.default_expression = Some("total + 1".into());
            let orders = vec![
                field("customer", "link customers"),
                field("total", "int").indexed(),
                // The same word as in the other collection.
                field("phone", "string"),
                field("code", "string"),
                next,
            ];
            w.create_collection("orders", orders)?;
            let message = Some("the total is wrong".into());
            w.set_checks("orders", vec![Check { condition: "total >= 0".into(), message }])?;
            let double = Computed { name: "double".into(), expression: "total * 2".into() };
            w.set_computed("orders", vec![double])?;
            w.set_unique_together("orders", vec![names(&["customer", "code"])])?;
            let paid = Trigger { name: "paid".into(), rule: TRIGGER.into() };
            w.set_triggers("orders", vec![paid])?;
            w.set_schedules(vec![Schedule { name: "vips".into(), rule: ACTION.into() }])?;
            w.set_roles(vec![role(ROLE)])?;
            for (name, phone) in [("Ada", "1"), ("Bo", "phone"), ("Cy", "3")] {
                w.insert_json("customers", &object(json!({ "name": name, "phone": phone })))?;
            }
            let order = json!({ "customer": 1, "total": 10, "phone": "9", "code": "a" });
            w.insert_json("orders", &object(order)).map(drop)
        })
        .unwrap();
    test
}

fn rename_all(db: &Database) -> Result<Vec<Renamed>> {
    db.change_alone(|w| {
        Ok(vec![
            w.rename_field("customers", "phone", "mobile")?,
            w.rename_field("orders", "total", "amount")?,
            w.rename_field("orders", "double", "twice")?,
            w.rename_field("orders", "customer", "buyer")?,
            w.rename_collection("customers", "clients")?,
            w.rename_collection("orders", "sales")?,
        ])
    })
}

/// Uses each rule, and returns all that a client can see of the results.
fn work(test: &TestDb, n: &Names) -> Vec<String> {
    let Names { customers, phone, orders, customer, total, double } = n;
    let mut seen = Vec::new();
    let mut insert = |record: Json| {
        let record = object(record);
        match test.db.change_alone(|w| w.insert_json(orders, &record)) {
            Ok(id) => seen.push(id.to_string()),
            error => seen.push(input(error).0.name().to_owned()),
        }
    };
    insert(json!({ *customer: 2, *total: 7, "phone": "8", "code": "a" }));
    insert(json!({ *customer: 2, *total: 7, "code": "a" }));
    insert(json!({ *customer: 3, *total: -1 }));
    insert(json!({ *customer: 9, *total: 1 }));
    let large = object(json!({ *total: 200, "phone": "555" }));
    test.db.change_alone(|w| w.update_json(orders, 1, &large)).unwrap();
    let Value::Timestamp(at) =
        Value::from_text("2100-01-10T12:00:00Z", &Type::Timestamp, Zone::UTC).unwrap()
    else {
        panic!("no time")
    };
    let done = test.db.change_alone(|w| w.run_schedule("vips", at)).unwrap().unwrap();
    seen.push(done.writes.to_string());

    let queries = [
        format!("{customers} | sort id | select id, name, {phone}, vip"),
        format!("{orders} | sort id | select id, {customer}, {total}, phone, code, next, {double}"),
        format!("{orders} | where {customer}.{phone} = \"555\" | select id"),
        format!("{customers} | where has({orders}) and {phone} != \"x\" | sort id | select id"),
        format!("{orders} | agg sum({total}), max({double})"),
        "log | select text".to_owned(),
    ];
    let limited = test.db.read_as(Some(&staff())).unwrap();
    for query in &queries {
        seen.push(test.rows(query));
        let rows = limited.query(query, &QueryOptions::default());
        seen.push(rows.map_or_else(|_| "refused".into(), |result| format!("{:?}", result.rows)));
    }
    seen
}

#[test]
fn each_rule_means_the_same_after_the_renames() {
    let (old, new) = (shop("rename-old"), shop("rename-new"));
    let renamed = rename_all(&new.db).unwrap();
    let rules = |i: usize| renamed[i].rules.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(rules(0), ["the trigger 'paid' of orders", "the role 'staff'"]);
    assert_eq!(
        rules(1),
        [
            "the computed field 'double' of orders",
            "the default of 'next' of orders",
            "the check 'total >= 0' of orders",
            "the trigger 'paid' of orders",
            "the role 'staff'",
        ]
    );
    assert!(rules(2).is_empty());
    assert_eq!(rules(3), ["unique (customer, code) of orders", "the trigger 'paid' of orders"]);
    assert_eq!(rules(4).len(), 3);
    assert_eq!(rules(5), ["the scheduled action 'vips'", "the role 'staff'"]);
    assert_eq!(renamed.iter().map(|one| one.links).collect::<Vec<_>>(), [0, 0, 0, 0, 1, 0]);
    assert_eq!(renamed.iter().filter(|one| one.is_first).count(), 1);
    assert!(renamed[0].is_first);

    let catalog = new.db.read().unwrap().catalog().clone();
    let sales = catalog.collection("sales").unwrap();
    assert_eq!(
        sales.triggers[0].rule,
        "on update when amount > 100 do insert log { text: phone }; \
         update clients where id = new.buyer set mobile = new.phone"
    );
    assert_eq!(
        catalog.schedules[0].rule,
        "every day at 09:00 do update clients where has(sales) set vip = true"
    );
    // The text value stays, although it is the same word.
    assert_eq!(
        catalog.roles[0].rule,
        "read clients where mobile != \"phone\"; write sales where amount < 1000"
    );
    assert_eq!(sales.checks[0].condition, "amount >= 0");
    assert_eq!(sales.checks[0].message.as_deref(), Some("the total is wrong"));
    assert_eq!(sales.fields[4].default_expression.as_deref(), Some("amount + 1"));
    assert_eq!(sales.fields[0].ty, Type::Link("clients".into()));
    assert_eq!(sales.together[0].fields, ["buyer", "code"]);

    let seen = work(&old, &OLD);
    assert_eq!(work(&new, &NEW), seen);
    assert_eq!(seen[..5], ["2", "not_unique", "check_failed", "broken_link", "2"]);
    new.db.check().unwrap();
}

#[test]
fn a_copy_and_an_upgrade_keep_the_new_and_the_old_names() {
    let test = shop("rename-files");
    rename_all(&test.db).unwrap();
    let copy = test.path("copy.lobster");
    test.db.backup(&copy).unwrap();
    Database::upgrade(&copy).unwrap();
    let again = Database::open(&copy).unwrap();
    again.check().unwrap();
    assert_eq!(
        again.read().unwrap().catalog().collections,
        test.db.read().unwrap().catalog().collections
    );
    let result = again.change_alone(|w| w.create_collection("orders", vec![field("a", "int")]));
    assert_eq!(input(result).0, ErrorCode::NameRetired);
    let old = again.read().unwrap().catalog().old_names().to_vec();
    let pairs: Vec<_> = old.iter().map(|one| (one.name.as_str(), one.to.as_deref())).collect();
    assert_eq!(pairs, [("customers", Some("clients")), ("orders", Some("sales"))]);
    assert!(old.iter().all(|one| one.at <= Timestamp::now()));
}

#[test]
fn a_wrong_name_changes_nothing() {
    let test = shop("rename-names");
    let before = test.db.read().unwrap().catalog().clone();
    let long = "a".repeat(101);
    let refused = |names: [&str; 3], code: ErrorCode| {
        let [collection, name, to] = names;
        let result = test.db.change_alone(|w| match name {
            "" => w.rename_collection(collection, to),
            _ => w.rename_field(collection, name, to),
        });
        let (found, message) = input(result);
        assert_eq!(found, code, "{names:?}: {message}");
        assert_eq!(*test.db.read().unwrap().catalog(), before);
    };
    for to in ["", "a b", "Null", "TRUE", "not", "NOT", "id", "and", &long] {
        refused(["orders", "total", to], ErrorCode::InvalidInput);
        refused(["orders", "double", to], ErrorCode::InvalidInput);
        refused(["orders", "", to], ErrorCode::InvalidInput);
    }
    for to in ["code", "double"] {
        refused(["orders", "total", to], ErrorCode::InvalidInput);
    }
    refused(["orders", "double", "total"], ErrorCode::InvalidInput);
    refused(["orders", "", "customers"], ErrorCode::InvalidInput);
    refused(["orders", "customer", "old"], ErrorCode::InvalidInput);
    refused(["orders", "customer", "new"], ErrorCode::InvalidInput);
    refused(["orders", "total", "total"], ErrorCode::SameName);
    refused(["orders", "", "orders"], ErrorCode::SameName);
    refused(["orders", "nothing", "a"], ErrorCode::UnknownName);
    refused(["nothing", "", "a"], ErrorCode::UnknownName);
    refused(["nothing", "a", "b"], ErrorCode::UnknownName);
}

/// Some names are words of the language. Such a rename works, or it is refused as a whole.
#[test]
fn a_word_of_the_language_breaks_no_rule() {
    for (i, word) in
        ["set", "where", "do", "when", "on", "has", "now", "today", "me", "old", "new", "every"]
            .into_iter()
            .enumerate()
    {
        let test = shop(&format!("rename-word-{i}"));
        let before = test.db.read().unwrap().catalog().clone();
        let result = test.db.change_alone(|w| {
            w.rename_field("orders", "total", word)?;
            w.rename_field("customers", "phone", word)
        });
        if result.is_err() {
            input(result);
            assert_eq!(*test.db.read().unwrap().catalog(), before, "{word}");
            continue;
        }
        let new = Names { phone: word, total: word, ..OLD };
        assert_eq!(work(&test, &new), work(&shop(&format!("rename-same-{i}")), &OLD), "{word}");
    }
}

#[test]
fn a_rule_that_cannot_change_stops_the_rename() {
    let test = shop("rename-refused");
    let rename = |to: &str| test.db.change_alone(|w| w.rename_field("orders", "code", to));
    let check = Check { condition: format!("code != \"{}\"", "x".repeat(980)), message: None };
    test.db.change_alone(|w| w.set_checks("orders", vec![check.clone()])).unwrap();
    let (_, message) = input(rename(&"n".repeat(50)));
    assert!(message.contains("more than 1000 bytes"), "{message}");
    rename("label").unwrap();

    // One condition for two collections cannot have two names.
    let both = role("read customers, orders where phone != \"x\"");
    test.db.change_alone(|w| w.set_roles(vec![both.clone()])).unwrap();
    let phone = |w: &mut Writer<'_>| w.rename_field("customers", "phone", "mobile");
    let (_, message) = input(test.db.change_alone(phone));
    assert!(message.contains("the role 'staff'"), "{message}");
    // Another client does not learn which rule it is.
    let (code, message) = input(test.db.change_alone(|w| {
        w.keep_roles();
        phone(w)
    }));
    assert_eq!(code, ErrorCode::OwnerOnly);
    assert!(message.contains("a saved rule") && !message.contains("staff"), "{message}");
    // The owner can write the role in two parts in the same request.
    let parts = role("read customers where phone != \"x\"; read orders where phone != \"x\"");
    test.db
        .change_alone(|w| {
            w.set_roles(vec![parts.clone()])?;
            phone(w)
        })
        .unwrap();
    assert_eq!(
        test.db.read().unwrap().catalog().roles[0].rule,
        "read customers where mobile != \"x\"; read orders where phone != \"x\""
    );
}

#[test]
fn an_old_name_needs_the_owner() {
    let test = shop("rename-retired");
    let db = &test.db;
    db.change_alone(|w| w.rename_field("customers", "phone", "mobile")).unwrap();
    db.change_alone(|w| w.rename_collection("log", "lines")).unwrap();
    let int = |name: &str| vec![field(name, "int")];
    let phone = Computed { name: "phone".into(), expression: "name".into() };
    let use_again = |w: &mut Writer<'_>, i: usize| match i {
        0 => w.rename_field("customers", "name", "phone").map(drop),
        1 => w.add_fields("customers", int("phone"), &Map::new()).map(drop),
        2 => w.set_computed("customers", vec![phone.clone()]),
        3 => w.create_collection("log", int("a")),
        _ => w.rename_collection("orders", "log").map(drop),
    };
    for i in 0..5 {
        let (code, message) = input(db.change_alone(|w| use_again(w, i)));
        assert_eq!(code, ErrorCode::NameRetired, "{i}: {message}");
        assert!(message.contains(if i < 3 { "mobile" } else { "lines" }), "{message}");
        // Another client does not learn the name of today.
        let (code, message) = input(db.change_alone(|w| {
            w.keep_roles();
            use_again(w, i)
        }));
        assert_eq!(code, ErrorCode::NameRetired, "{i}: {message}");
        assert!(message.contains("used before"), "{message}");
        assert!(!message.contains("mobile") && !message.contains("lines"), "{message}");
        // Another name in the list does not help.
        let (code, _) = input(db.change_alone(|w| {
            w.reuse_names(&names(&["other"]))?;
            use_again(w, i)
        }));
        assert_eq!(code, ErrorCode::NameRetired);
        db.dry_run(|_, w| {
            w.reuse_names(&names(&["phone", "log"]))?;
            use_again(w, i)
        })
        .unwrap();
    }
    let (code, _) = input(db.change_alone(|w| {
        w.keep_roles();
        w.reuse_names(&names(&["phone"]))
    }));
    assert_eq!(code, ErrorCode::OwnerOnly);

    // The same field can have its own old name again, and another collection can use it.
    db.change_alone(|w| w.add_fields("lines", int("phone"), &Map::new())).unwrap();
    db.change_alone(|w| w.rename_field("customers", "mobile", "phone")).unwrap();
    let customers = db.read().unwrap().catalog().collection("customers").unwrap().clone();
    let old: Vec<_> = customers.old_names().iter().map(|old| old.name.as_str()).collect();
    assert_eq!(old, ["mobile"]);
    db.check().unwrap();
}

/// Without this, a client could give the name of a computed field that is gone to a stored one.
#[test]
fn the_name_of_a_removed_field_needs_the_owner_too() {
    let test = shop("rename-removed");
    let as_other = |run: &dyn Fn(&mut Writer<'_>) -> Result<()>| {
        test.db.dry_run(|_, w| {
            w.keep_roles();
            run(w)
        })
    };
    let remove = |w: &mut Writer<'_>| w.set_computed("orders", Vec::new());
    let rename = |w: &mut Writer<'_>, name: &str, to: &str| {
        w.rename_field("orders", name, to).map(drop)
    };
    as_other(&|w| {
        rename(w, "double", "sum2")?;
        remove(w)?;
        rename(w, "code", "other")
    })
    .unwrap();
    type Way<'a> = &'a dyn Fn(&mut Writer<'_>) -> Result<()>;
    let ways: [Way<'_>; 5] = [
        &|w| {
            rename(w, "double", "sum2")?;
            remove(w)?;
            rename(w, "code", "sum2")?;
            rename(w, "sum2", "double")
        },
        &|w| {
            rename(w, "double", "sum2")?;
            remove(w)?;
            rename(w, "code", "double")
        },
        &|w| {
            remove(w)?;
            rename(w, "code", "double")
        },
        &|w| {
            remove(w)?;
            w.add_fields("orders", vec![field("double", "int")], &Map::new()).map(drop)
        },
        &|w| {
            remove(w)?;
            let again = Computed { name: "double".into(), expression: "total * 3".into() };
            w.set_computed("orders", vec![again])
        },
    ];
    for (i, way) in ways.into_iter().enumerate() {
        let (code, message) = input(as_other(way));
        assert_eq!(code, ErrorCode::NameRetired, "{i}: {message}");
    }
    // Another expression removes nothing, and the owner can use the name again.
    test.db
        .change_alone(|w| {
            let other = Computed { name: "double".into(), expression: "total * 3".into() };
            w.set_computed("orders", vec![other.clone()])?;
            assert!(!w.is_first_old_name());
            remove(w)?;
            assert!(w.is_first_old_name());
            w.reuse_names(&names(&["double"]))?;
            w.set_computed("orders", vec![other])
        })
        .unwrap();
    test.db.check().unwrap();
}

/// A program with a saved query, such as the frame of a published chart, must get an error after a
/// rename, and never the data of something else.
#[test]
fn a_saved_query_with_an_old_name_gets_an_error_and_no_data() {
    let test = shop("rename-frame");
    let queries = ["orders | agg sum(total)", "customers | where phone = \"3\" | select name"];
    let ask = |query: &str, access: Option<&Access>| {
        test.db.read_as(access).and_then(|s| s.query(query, &QueryOptions::default()))
    };
    let clients = [None, Some(staff())];
    for client in &clients {
        for query in queries {
            assert_eq!(ask(query, client.as_ref()).unwrap().rows.len(), 1, "{query}");
        }
    }
    let gives_nothing = || {
        for client in &clients {
            for query in queries {
                let (code, message) = input(ask(query, client.as_ref()));
                assert_eq!(code, ErrorCode::UnknownName, "{query}: {message}");
            }
        }
    };
    test.db
        .change_alone(|w| {
            w.rename_field("orders", "total", "amount")?;
            w.rename_field("customers", "phone", "mobile")
        })
        .unwrap();
    gives_nothing();
    test.db
        .change_alone(|w| {
            w.rename_collection("orders", "sales")?;
            w.rename_collection("customers", "clients")
        })
        .unwrap();
    gives_nothing();
    // Only the owner can bring an old name back, and the role still does not see what has it.
    test.db
        .change_alone(|w| {
            w.reuse_names(&names(&["orders"]))?;
            let fields = vec![field("code", "string"), field("total", "int")];
            w.create_collection("orders", fields)
        })
        .unwrap();
    let staff = staff();
    assert_eq!(input(ask(queries[0], Some(&staff))).0, ErrorCode::UnknownName);
}

#[test]
fn a_computed_field_of_a_role_can_move_in_its_list() {
    let test = shop("rename-move");
    let one = |name: &str, expression: &str| Computed {
        name: name.into(),
        expression: expression.into(),
    };
    let rule = role("read orders where double > 10");
    test.db.change_alone(|w| w.set_roles(vec![rule.clone()])).unwrap();
    let moved = vec![one("half", "total / 2"), one("double", "total * 2")];
    test.db
        .change_alone(|w| {
            w.keep_roles();
            w.set_computed("orders", moved.clone())
        })
        .unwrap();
    let count = || {
        let snapshot = test.db.read_as(Some(&staff())).unwrap();
        snapshot.query("orders | select id", &QueryOptions::default()).unwrap().rows.len()
    };
    assert_eq!(count(), 1);
    // The owner can give it another expression, and nobody else can.
    let other = vec![one("double", "total"), one("half", "total / 2")];
    let set = |w: &mut Writer<'_>| w.set_computed("orders", other.clone());
    let (code, message) = input(test.db.change_alone(|w| {
        w.keep_roles();
        set(w)
    }));
    assert_eq!(code, ErrorCode::NotAllowed);
    assert!(!message.contains("staff"), "{message}");
    let roles = test.db.dry_run(|_, w| {
        set(w)?;
        w.changed_roles()
    });
    assert_eq!(roles.unwrap(), ["staff"]);
    test.db.change_alone(set).unwrap();
    assert_eq!(count(), 0);
    // Without the field, the rule does not work. Only the owner sees which one.
    for is_owner in [true, false] {
        let (_, message) = input(test.db.change_alone(|w| {
            if !is_owner {
                w.keep_roles();
            }
            w.set_computed("orders", Vec::new())
        }));
        assert_eq!(message.contains("staff"), is_owner, "{message}");
    }
}

#[test]
fn a_dry_run_of_the_owner_names_the_roles_that_can_show_something_else() {
    let test = TestDb::new("rename-changed-roles");
    test.db
        .change_alone(|w| {
            let fields = vec![
                field("state", "choice [open, sent, paid]"),
                field("total", "decimal"),
                field("due", "date"),
                field("note", "string"),
            ];
            w.create_collection("orders", fields)?;
            let roles = [
                ("states", "read orders where state < \"paid\""),
                ("totals", "read orders where total > 5"),
                ("notes", "read orders where note = \"x\""),
                ("all", "read orders"),
            ];
            w.set_roles(roles.map(|(n, r)| Role { name: n.into(), rule: r.into() }).to_vec())
        })
        .unwrap();
    let see = |is_owner: bool, change: &dyn Fn(&mut Writer<'_>) -> Result<()>| {
        test.db
            .dry_run(|_, w| {
                if !is_owner {
                    w.keep_roles();
                }
                change(w)?;
                w.changed_roles()
            })
            .unwrap()
    };
    let order = names(&["paid", "sent", "open"]);
    let choices =
        |w: &mut Writer<'_>| w.set_choices("orders", "state", &order, &Replace::default());
    assert_eq!(see(true, &choices), ["states"]);
    assert_eq!(see(true, &|w| w.set_currency("orders", "total", "EUR")), ["totals"]);
    let zone = |w: &mut Writer<'_>| w.set_zone(Zone::find("Europe/Berlin")?);
    assert_eq!(see(true, &zone), ["notes", "states", "totals"]);
    // A new name changes nothing, and an earlier change stays in the list after it.
    let rename = |w: &mut Writer<'_>| w.rename_field("orders", "state", "status").map(drop);
    assert!(see(true, &rename).is_empty());
    let both = |w: &mut Writer<'_>| choices(w).and_then(|()| rename(w));
    assert_eq!(see(true, &both), ["states"]);
    let index = |w: &mut Writer<'_>| w.create_index("orders", "note");
    assert!(see(true, &index).is_empty());
    assert!(see(false, &index).is_empty());
}

/// The budget of a server with 512 MiB is 32 MiB for one request.
#[test]
fn many_renames_need_little_memory() {
    let test = TestDb::new("rename-memory");
    let field_of = |i: usize| format!("n{i}");
    test.db
        .change_alone(|w| {
            w.create_collection("a", vec![field("n0", "int")])?;
            let check = |i: usize| {
                let condition = format!("n0 != {i} and \"{}\" != \"\"", "x".repeat(900));
                Check { condition, message: None }
            };
            w.set_checks("a", (0..100).map(check).collect())
        })
        .unwrap();
    let rename = |count: usize, bytes: u64, is_owner: bool| {
        test.db.dry_run(|_, w| {
            if !is_owner {
                w.keep_roles();
            }
            w.limit_memory(bytes);
            let rename = |i: usize| w.rename_field("a", &field_of(i), &field_of(i + 1));
            (0..count).map(rename).collect::<Result<Vec<_>>>()
        })
    };
    let renamed = rename(100, 32 << 20, true).unwrap();
    assert!(renamed.iter().all(|one| (one.rules.len(), one.rule_count) == (100, 100)));
    // The texts count, so a small budget stops the request early.
    assert_eq!(input(rename(100, 4 << 20, true)).0, ErrorCode::WriteTooLarge);
    // The last 10 old names of a collection are for the owner.
    let renamed = rename(90, 4 << 20, false).unwrap();
    assert!(renamed.iter().all(|one| (one.rules.len(), one.rule_count) == (0, 100)));
    for (is_owner, count, text) in
        [(true, 101, "at most 100 renames"), (false, 91, "only the owner can add more than 90")]
    {
        let (code, message) = input(rename(count, 32 << 20, is_owner));
        assert_eq!(code, ErrorCode::TooManyRenames);
        assert!(message.contains(text), "{message}");
    }
}

#[test]
fn two_fields_can_exchange_their_names() {
    let test = shop("rename-swap");
    let swap = |reuse: &[&str]| {
        test.db.change_alone(|w| {
            w.reuse_names(&names(reuse))?;
            w.rename_field("orders", "phone", "between")?;
            w.rename_field("orders", "code", "phone")?;
            w.rename_field("orders", "between", "code").map(drop)
        })
    };
    for part in [&[][..], &["phone"], &["code"]] {
        assert_eq!(input(swap(part)).0, ErrorCode::NameRetired, "{part:?}");
    }
    swap(&["phone", "code"]).unwrap();
    assert_eq!(test.rows("orders | select phone, code"), r#"[["a","9"]]"#);
    test.db.check().unwrap();
}

#[test]
fn a_collection_has_at_most_100_old_names() {
    let test = shop("rename-many");
    test.db
        .change_alone(|w| {
            let mut name = "code".to_owned();
            (0..100).try_for_each(|i| {
                let next = format!("code{i}");
                w.rename_field("orders", &name, &next)?;
                name = next;
                Ok(())
            })
        })
        .unwrap();
    let rename = |to: &str| test.db.change_alone(|w| w.rename_field("orders", "code99", to));
    assert_eq!(input(rename("more")).0, ErrorCode::TooManyRenames);
    rename("code").unwrap();
    assert_eq!(test.rows("orders | select code"), r#"[["a"]]"#);
    test.db.check().unwrap();
}

#[test]
fn a_client_that_is_not_the_owner_changes_no_rule_of_the_owner() {
    let test = shop("rename-rights");
    let as_other = |collection: &str, name: &str, to: &str| {
        test.db.change_alone(|w| {
            w.keep_roles();
            w.rename_field(collection, name, to)
        })
    };
    for (collection, name) in [("orders", "total"), ("customers", "phone"), ("customers", "vip")] {
        let (code, message) = input(as_other(collection, name, "other"));
        assert_eq!(code, ErrorCode::OwnerOnly, "{message}");
        assert!(message.contains("a saved rule"), "{message}");
        for secret in ["paid", "vips", "staff"] {
            assert!(!message.contains(secret), "{message}");
        }
    }
    // Checks, defaults and computed fields are not only for the owner.
    let renamed = as_other("orders", "double", "twice").unwrap();
    assert!(renamed.rules.is_empty());
    as_other("customers", "name", "full_name").unwrap();

    let refused = ["orders", "log", "nothing"].map(|collection| {
        let field = test.db.change_alone(|w| {
            w.limit_to(&staff())?;
            w.rename_field(collection, "total", "a")
        });
        let whole = test.db.change_alone(|w| {
            w.limit_to(&staff())?;
            w.rename_collection(collection, "a")
        });
        (input(field), input(whole))
    });
    assert_eq!((refused[0].0.0, refused[0].1.0), (ErrorCode::NotAllowed, ErrorCode::NotAllowed));
    assert!(refused.iter().all(|error| *error == refused[0]), "{refused:?}");
}

#[test]
fn a_role_never_follows_a_name_to_another_collection() {
    let test = shop("rename-role");
    test.db
        .change_alone(|w| {
            w.rename_collection("customers", "clients")?;
            w.reuse_names(&names(&["customers"]))?;
            w.create_collection("customers", vec![field("phone", "string")])?;
            w.insert_json("customers", &object(json!({ "phone": "private" }))).map(drop)
        })
        .unwrap();
    let snapshot = test.db.read_as(Some(&staff())).unwrap();
    let ask = |query: &str| snapshot.query(query, &QueryOptions::default());
    assert_eq!(input(ask("customers")).0, ErrorCode::UnknownName);
    assert_eq!(ask("clients | select name").unwrap().rows.len(), 2);

    // The same for a field, in one request.
    test.db
        .change_alone(|w| {
            w.rename_field("clients", "phone", "mobile")?;
            w.reuse_names(&names(&["phone"]))?;
            w.rename_field("clients", "name", "phone")
        })
        .unwrap();
    let rule = test.db.read().unwrap().catalog().roles[0].rule.clone();
    assert!(rule.starts_with("read clients where mobile != \"phone\";"), "{rule}");
}

#[test]
fn the_history_uses_the_names_of_today() {
    let test = shop("rename-history");
    let first = last(&test);
    let name = object(json!({ "name": "Eve", "phone": "2" }));
    test.db.change_alone(|w| w.update_json("customers", 1, &name)).unwrap();
    let updated = last(&test);
    test.db
        .change_alone(|w| {
            w.rename_field("customers", "phone", "mobile")?;
            w.rename_collection("customers", "clients")
        })
        .unwrap();
    let log = test.db.read().unwrap().changes(None, 1).unwrap().remove(0);
    assert_eq!(
        log.renamed,
        ["renamed customers.phone to customers.mobile", "renamed customers to clients"]
    );
    let query = format!("clients as of change {first} | where id = 1 | select name, mobile");
    assert_eq!(test.rows(&query), r#"[["Ada","1"]]"#);
    let old = test.db.query(&format!("customers as of change {first}"), &QueryOptions::default());
    assert_eq!(input(old).0, ErrorCode::UnknownName);

    let undo = |number: u64| test.db.change_alone(|w| w.undo(number).map(drop));
    assert!(input(undo(log.number)).1.contains("rename to the old name"));
    undo(updated).unwrap();
    assert_eq!(test.rows("clients | where id = 1 | select name, mobile"), r#"[["Ada","1"]]"#);
    test.db.check().unwrap();
}

#[test]
fn a_dry_run_and_a_failure_keep_the_file_as_it_was() {
    let test = shop("rename-dry");
    let rename = |w: &mut Writer<'_>| w.rename_collection("orders", "sales");
    for _ in 0..2 {
        // Each time it would be the first rename.
        assert!(test.db.dry_run(|_, w| rename(w)).unwrap().is_first);
        let failed = test.db.change_alone(|w| {
            assert!(rename(w)?.is_first);
            w.insert_json("orders", &Map::new())
        });
        assert_eq!(input(failed).0, ErrorCode::UnknownName);
    }
    assert!(test.db.change_alone(rename).unwrap().is_first);
    assert!(!test.db.change_alone(|w| w.rename_collection("log", "lines")).unwrap().is_first);
}

/// The file of an earlier version has each kind of rule too.
#[test]
fn an_old_file_can_have_new_names() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/release-0.1.0.lobster");
    let test = TestDb::new("rename-old-file");
    let path = test.path("shop.lobster");
    fs::copy(old, &path).unwrap();
    let db = Database::open(&path).unwrap();
    let before = db.read().unwrap().catalog().clone();
    let rows = |db: &Database, end: &str| -> Vec<String> {
        let names = before.collections.iter().map(|collection| format!("{}{end}", collection.name));
        let one = |name: String| db.query(&name, &QueryOptions::default()).unwrap().rows;
        names.map(|name| format!("{:?}", one(name))).collect()
    };
    let content = rows(&db, "");
    db.change_alone(|w| {
        for collection in &before.collections {
            let stored = collection.fields.iter().map(|field| &field.name);
            for name in stored.chain(collection.computed.iter().map(|field| &field.name)) {
                w.rename_field(&collection.name, name, &format!("{name}_x"))?;
            }
            w.rename_collection(&collection.name, &format!("{}_x", collection.name))?;
        }
        Ok(())
    })
    .unwrap();
    db.check().unwrap();
    assert_eq!(rows(&db, "_x"), content);
    drop(db);
    Database::upgrade(&path).unwrap();
    let db = Database::open(&path).unwrap();
    db.check().unwrap();
    assert_eq!(rows(&db, "_x"), content);
}

#[test]
fn a_crash_leaves_all_of_the_rename_or_nothing() {
    let start = |db: &Database| {
        db.change_alone(|w| {
            w.set_history(Some(History { days: None }))?;
            w.create_collection("items", vec![field("text", "string").indexed()])?;
            w.create_collection("parts", vec![field("item", "link items")])?;
            let check = Check { condition: "text != \"\"".into(), message: None };
            w.set_checks("items", vec![check])?;
            let item = object(json!({ "text": "x" }));
            (0..100).try_for_each(|_| w.insert_json("items", &item).map(drop))
        })
        .unwrap();
    };
    let change = |db: &Database| {
        db.change_alone(|w| {
            w.rename_field("items", "text", "title")?;
            w.rename_collection("items", "things")
        })
        .unwrap();
    };
    journal::crash("rename-crash", start, change, |db| {
        let catalog = db.read().unwrap().catalog().clone();
        let is_new = catalog.collection("things").is_ok();
        let (collection, field) = if is_new { ("things", "title") } else { ("items", "text") };
        assert_eq!(catalog.old_names().len(), usize::from(is_new));
        assert_eq!(catalog.collections[0].old_names().len(), usize::from(is_new));
        assert_eq!(catalog.collections[1].fields[0].ty, Type::Link(collection.into()));
        let query = format!("{collection} | where {field} = \"x\" | select id");
        assert_eq!(db.query(&query, &QueryOptions::default()).unwrap().rows.len(), 100);
        is_new
    });
}
