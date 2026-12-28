//! Writes that the database does itself after a write.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::time::Duration;

use common::TestDb;
use honk_core::{Database, Field, History, Trigger, Type, Value, Writer};
use serde_json::{Value as Json, json};

fn trigger(name: &str, rule: &str) -> Trigger {
    Trigger { name: name.to_owned(), rule: rule.to_owned() }
}

fn insert(w: &mut Writer<'_>, collection: &str, record: &Json) -> honk_core::Result<u64> {
    w.insert_json(collection, record.as_object().unwrap())
}

fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    test.db
        .change(|w| {
            let choice: Type = "choice [draft, sent, paid]".parse().unwrap();
            w.create_collection(
                "products",
                vec![Field::new("sku", Type::String).indexed(), Field::new("stock", Type::Int)],
            )?;
            w.create_collection(
                "orders",
                vec![
                    Field::new("status", choice),
                    Field::new("total", "money EUR".parse().unwrap()),
                    Field::new("product", Type::Link("products".into())),
                    Field::new("quantity", Type::Int),
                ],
            )?;
            w.create_collection(
                "payments",
                vec![
                    Field::new("order", Type::Link("orders".into())),
                    Field::new("amount", "money EUR".parse().unwrap()),
                    Field::new("at", Type::Timestamp),
                    Field::new("note", Type::String),
                ],
            )?;
            w.set_history(Some(History { days: None }))?;
            for sku in ["hat", "rope"] {
                insert(w, "products", &json!({ "sku": sku, "stock": 10 }))?;
            }
            Ok(())
        })
        .unwrap();
    test
}

fn set(db: &Database, collection: &'static str, triggers: Vec<Trigger>) -> String {
    let result = db.change(move |w| w.set_triggers(collection, triggers.clone()));
    result.map_or_else(|error| error.to_string(), |()| String::new())
}

const PAY: &str = "on update when status = \"paid\" and old.status != \"paid\" \
                   do insert payments { order: id, amount: total, at: now(), note: status }";
const STOCK: &str = "on insert do update products where id = new.product \
                     set stock = stock - new.quantity";

#[test]
fn a_trigger_writes_in_the_same_change_and_an_undo_takes_all_back() {
    let test = shop("trigger-same");
    let db = &test.db;
    assert_eq!(set(db, "orders", vec![trigger("pay", PAY), trigger("stock", STOCK)]), "");
    let order = json!({ "status": "draft", "total": "9.50", "product": 2, "quantity": 3 });
    let (id, runs) =
        db.change(move |w| Ok((insert(w, "orders", &order)?, w.trigger_runs().to_vec()))).unwrap();
    assert_eq!((runs.len(), runs[0].trigger.as_str(), runs[0].writes), (1, "stock", 1));
    assert_eq!(runs[0].changed["products"], [2]);
    assert_eq!(test.rows("products | select id, stock"), "[[1,10],[2,7]]");
    assert_eq!(test.rows("payments"), "[]");

    let status = |status: &'static str| {
        db.change(move |w| {
            w.update_json("orders", id, json!({ "status": status }).as_object().unwrap())?;
            w.change_number()
        })
        .unwrap()
    };
    status("sent");
    assert_eq!(test.rows("payments"), "[]");
    let paid = status("paid").unwrap();
    assert_eq!(test.rows("payments | select order, amount, note"), "[[1,9.5,\"paid\"]]");
    // The same status again is not a change.
    status("paid");
    assert_eq!(test.rows("payments | agg count()"), "[[1]]");
    db.change(move |w| w.undo(paid).map(drop)).unwrap();
    assert_eq!(test.rows("payments"), "[]");
    assert_eq!(test.rows("orders | select status"), "[[\"sent\"]]");
    assert_eq!(test.rows("products | select id, stock"), "[[1,10],[2,7]]");
    db.check().unwrap();
}

#[test]
fn an_error_of_a_trigger_stops_the_complete_change() {
    let test = shop("trigger-error");
    let db = &test.db;
    db.change(|w| {
        let check = honk_core::Check { condition: "stock >= 0".into(), message: None };
        w.set_checks("products", vec![check])
    })
    .unwrap();
    assert_eq!(set(db, "orders", vec![trigger("stock", STOCK)]), "");
    let error = db
        .change(|w| insert(w, "orders", &json!({ "product": 1, "quantity": 11 })))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("the trigger 'stock' of orders: products: the record breaks"),
        "{error}"
    );
    assert_eq!(test.rows("orders"), "[]");
    assert_eq!(test.rows("products | select stock"), "[[10],[10]]");
}

#[test]
fn a_delete_uses_the_old_values_and_waiting_index_changes() {
    let test = shop("trigger-delete");
    let db = &test.db;
    let rule = "on delete do delete payments where order = old.id; \
                update products where sku = \"hat\" set stock = stock + old.quantity;";
    assert!(set(db, "orders", vec![trigger("clean", rule)]).is_empty());
    db.change(|w| {
        let id = insert(w, "orders", &json!({ "quantity": 5 }))?;
        for _ in 0..3 {
            insert(w, "payments", &json!({ "order": id }))?;
        }
        w.delete("orders", id)?;
        assert_eq!(w.trigger_runs()[0].writes, 4);
        Ok(())
    })
    .unwrap();
    // In `where`, a name without a word before it is a field of the other collection.
    assert_eq!(test.rows("payments"), "[]");
    assert_eq!(test.rows("products | select stock"), "[[15],[10]]");
    db.check().unwrap();
}

#[test]
fn a_trigger_does_not_start_itself_and_a_chain_has_an_end() {
    let test = shop("trigger-chain");
    let db = &test.db;
    let own = "on insert, update do update products where id = new.id set stock = stock + 1";
    assert_eq!(set(db, "products", vec![trigger("own", own)]), "");
    db.change(|w| insert(w, "products", &json!({ "sku": "a", "stock": 0 }))).unwrap();
    assert_eq!(test.rows("products | where sku = \"a\" | select stock"), "[[1]]");

    // Each trigger of the chain has another name, so no trigger starts itself.
    let next: Vec<Trigger> = (0..9)
        .map(|i| {
            let rule = format!(
                "on insert when stock = {i} do insert products {{ sku: \"c\", stock: {} }}",
                i + 1
            );
            trigger(&format!("t{i}"), &rule)
        })
        .collect();
    assert_eq!(set(db, "products", next[..8].to_vec()), "");
    db.change(|w| insert(w, "products", &json!({ "stock": 0 }))).unwrap();
    assert_eq!(test.rows("products | where sku = \"c\" | agg count()"), "[[8]]");
    assert_eq!(set(db, "products", next), "");
    let error = db.change(|w| insert(w, "products", &json!({ "stock": 0 }))).unwrap_err();
    assert!(error.to_string().contains("at most 8 triggers"), "{error}");
    assert_eq!(test.rows("products | where sku = \"c\" | agg count()"), "[[8]]");
}

#[test]
fn a_trigger_has_limits() {
    let test = shop("trigger-limits");
    let db = &test.db;
    db.change(|w| (0..10_000).try_for_each(|_| insert(w, "payments", &json!({})).map(drop)))
        .unwrap();
    let all = "on insert do update payments where true set note = \"x\"";
    assert_eq!(set(db, "orders", vec![trigger("all", all)]), "");
    // A slow computer can also reach the limit of the time here.
    let one = db.change(|w| insert(w, "orders", &json!({})));
    if let Err(error) = &one {
        assert!(error.to_string().contains("too much time"), "{error}");
    }
    db.change(|w| insert(w, "payments", &json!({}))).unwrap();
    let error = db.change(|w| insert(w, "orders", &json!({}))).unwrap_err().to_string();
    assert!(error.contains("changes too many records of payments"), "{error}");
    let error = db
        .change(|w| {
            w.limit_triggers(Duration::ZERO);
            insert(w, "orders", &json!({}))
        })
        .unwrap_err();
    assert!(error.to_string().contains("too much time"), "{error}");
}

#[test]
fn a_wrong_rule_is_refused_before_it_is_in_the_file() {
    let test = shop("trigger-wrong");
    let db = &test.db;
    for (rule, expected) in [
        ("", "expected 'on'"),
        ("on insert", "expected 'do'"),
        ("on insert do", "expected insert, update or delete"),
        ("on read do delete orders where true", "expected insert, update or delete"),
        ("on insert do delete orders", "expected 'where'"),
        ("on insert do update orders where true", "expected 'set'"),
        ("on insert do insert orders { }", "expected a name"),
        ("on insert do insert shops { a: 1 }", "unknown collection 'shops'"),
        ("on insert do insert payments { amout: 1 }", "unknown field in payments 'amout'"),
        ("on insert do insert payments { amount: 1, amount: 2 }", "two values"),
        ("on insert do insert payments { amount: \"x\" }", "not a valid money EUR"),
        ("on insert do insert payments { at: total }", "'at' is a timestamp"),
        ("on insert do insert payments { order: other }", "unknown field"),
        ("on insert when total > \"abc\" do delete payments where true", "cannot compare"),
        ("on insert when status = \"piad\" do delete payments where true", "piad"),
        ("on insert when total do delete payments where true", "not a condition"),
        ("on insert when old.total > 1 do delete payments where true", "no old values"),
        ("on delete when new.total > 1 do delete payments where true", "no new values"),
        ("on insert when product.stock > 1 do delete payments where true", "own record"),
        ("on insert do delete payments where note = new.total", "cannot compare"),
        ("on insert do delete payments where order = id", "the id of the record that changes"),
        ("on insert do update payments where true set id = 5", "unknown field"),
        ("on insert do update payments where true set note = order.status", "another record"),
        ("on insert do delete orders where true\ndrop", "the text is wrong"),
        ("on insert do delete orders where true drop", "expected the end of the rule"),
    ] {
        let error = set(db, "orders", vec![trigger("t", rule)]);
        assert!(error.contains(expected), "{rule}: {error}");
    }
    let twice = vec![trigger("t", PAY), trigger("t", STOCK)];
    assert!(set(db, "orders", twice).contains("same name"));
    assert!(set(db, "orders", vec![trigger("a b", PAY)]).contains("a b"));

    // A later change of the schema cannot make a trigger wrong.
    assert_eq!(set(db, "orders", vec![trigger("pay", PAY)]), "");
    let error = db
        .change(|w| {
            let choices = ["draft".to_owned(), "sent".to_owned()];
            w.set_choices("orders", "status", &choices, &honk_core::Replace::new())
        })
        .unwrap_err();
    assert!(error.to_string().contains("the trigger 'pay' of orders"), "{error}");
}

#[test]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
fn a_purge_runs_no_trigger_and_the_file_names_the_feature() {
    let test = shop("trigger-purge");
    let db = &test.db;
    let copy = "on delete do insert payments { note: \"gone\" }";
    let names = |db: &Database| {
        let schema = db.read().unwrap().catalog().collection("orders").unwrap().clone();
        schema.triggers.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    let has_word = || {
        let bytes = std::fs::read(test.path("test.honk")).unwrap();
        bytes[..8192].windows(8).any(|part| part == b"triggers")
    };
    assert!(!has_word());
    assert_eq!(set(db, "orders", vec![trigger("copy", copy)]), "");
    assert!(has_word());
    assert_eq!(names(db), [format!("trigger copy: {copy}")]);
    db.change(|w| insert(w, "orders", &json!({}))).unwrap();
    db.change(|w| w.purge("orders", 1)).unwrap();
    assert_eq!(test.rows("payments"), "[]");
    db.change(|w| {
        let id = w.insert("orders", None, &[const { Value::Null }; 4])?;
        w.delete("orders", id)
    })
    .unwrap();
    assert_eq!(test.rows("payments | select note"), "[[\"gone\"]]");
}
