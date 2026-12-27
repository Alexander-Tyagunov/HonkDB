//! Roles: a client sees and writes only what its role permits.

#![allow(clippy::unwrap_used, clippy::panic, missing_docs, reason = "this is a test")]

use lobster_core::{
    Access, Computed, Field, File, History, NoteRight, QueryOptions, Role, Schedule, Sight,
    Trigger, Type, Value, Writer, Zone,
};
use serde_json::{Map, Value as Json, json};

mod common;
use common::TestDb;

const SALES: &str = "read customers where region = \"north\" or owner = me(); read products; \
                     write orders where owner = me()";

struct Shop(TestDb);

fn object(value: Json) -> Map<String, Json> {
    let Json::Object(object) = value else { panic!("not an object") };
    object
}

fn anna() -> Sight {
    Sight { access: Some(access("anna")), notes: NoteRight::None }
}

fn access(user: &str) -> Access {
    Access { role: "sales".into(), user: user.into() }
}

fn role(rule: &str) -> Role {
    Role { name: "sales".into(), rule: rule.into() }
}

/// With `only`, the database has just the records that this person can see.
fn shop(name: &str, only: Option<&str>) -> Shop {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let text = |name: &str| Field::new(name, Type::String);
    let link = |name: &str, to: &str| Field::new(name, Type::Link(to.into()));
    let customers = vec![text("name").indexed(), text("region"), text("owner")];
    writer.create_collection("customers", customers).unwrap();
    writer.create_collection("products", vec![text("name").unique()]).unwrap();
    writer.create_collection("secrets", vec![text("name")]).unwrap();
    let orders = vec![
        text("owner").indexed(),
        Field::new("total", Type::Int).indexed(),
        link("customer", "customers"),
        link("product", "products"),
        text("code").unique(),
        link("secret", "secrets"),
        Field::new("at", Type::Timestamp),
        Field::new("scan", Type::File),
    ];
    writer.create_collection("orders", orders).unwrap();
    let less = Computed { name: "less".into(), expression: "total - 1".into() };
    writer.set_computed("orders", vec![less]).unwrap();
    let mut seen = Vec::new();
    for i in 1..=60_u64 {
        let (region, owner) =
            (["north", "south"][i as usize % 2], ["anna", "bob"][i as usize % 3 / 2]);
        let is_seen = only.is_none_or(|user| region == "north" || owner == user);
        if is_seen {
            seen.push(i);
            let record =
                json!({"id": i, "name": format!("c{i}"), "region": region, "owner": owner});
            writer.insert_json("customers", &object(record)).unwrap();
        }
    }
    for i in 1..=5 {
        writer.insert_json("products", &object(json!({"id": i, "name": format!("p{i}")}))).unwrap();
    }
    if only.is_none() {
        writer.insert_json("secrets", &object(json!({"name": "s"}))).unwrap();
    }
    for i in 1..=600_u64 {
        let owner = ["anna", "bob", "anna", "eve"][i as usize % 4];
        if only.is_some_and(|user| user != owner) {
            continue;
        }
        // Bob has an order that would make a calculation fail.
        let total = if owner == "bob" { i64::MAX } else { (i * 7 % 101) as i64 };
        let customer = Some(i % 60 + 1).filter(|id| seen.contains(id));
        let record = json!({"id": i, "owner": owner, "total": total, "customer": customer,
            "product": i % 5 + 1, "code": format!("k{i}"),
            "at": format!("2026-03-{:02}T23:30:00Z", i % 28 + 1)});
        writer.insert_json("orders", &object(record)).unwrap();
    }
    writer.set_roles(vec![role(SALES)]).unwrap();
    writer.commit().unwrap();
    Shop(test)
}

fn options() -> QueryOptions {
    QueryOptions::default()
}

impl Shop {
    fn ask(&self, user: &str, query: &str) -> Result<String, String> {
        let snapshot = self.0.db.read_as(Some(&access(user))).map_err(|error| error.to_string())?;
        let result = snapshot.query(query, &options()).map_err(|error| error.to_string())?;
        Ok(format!("{:?}", result.rows))
    }

    /// The complete answer, so also what it tells about the work of the query.
    fn answer(&self, user: &str, query: &str) -> Result<String, String> {
        let snapshot = self.0.db.read_as(Some(&access(user))).map_err(|error| error.to_string())?;
        let result = snapshot.query(query, &options()).map_err(|error| error.to_string())?;
        Ok(result.into_json())
    }

    fn change<T: Send + 'static>(
        &self,
        user: &str,
        change: impl Fn(&mut Writer<'_>) -> lobster_core::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let access = access(user);
        let result = self.0.db.change(move |writer| {
            writer.limit_to(&access)?;
            change(writer)
        });
        result.map_err(|error| error.to_string())
    }

    fn insert(&self, collection: &'static str, record: Json) -> Result<u64, String> {
        let record = object(record);
        self.change("anna", move |writer| writer.insert_json(collection, &record))
    }

    fn update(&self, id: u64, record: Json) -> Result<(), String> {
        let record = object(record);
        self.change("anna", move |writer| writer.update_json("orders", id, &record))
    }
}

#[test]
fn a_query_gives_the_same_as_a_database_with_only_the_visible_records() {
    let all = shop("roles-all", None);
    for user in ["anna", "eve"] {
        let seen = shop(&format!("roles-only-{user}"), Some(user));
        for query in [
            "orders | agg count()",
            "orders | sort -id | take 7 | select id, total, less",
            "orders | skip 20 | take 5 | select id, owner",
            "orders | where total * 2 > 100 | select id, total",
            "orders | where total > 50 and customer.region = \"north\" | agg count(), sum(total)",
            "orders | sort total | take 9 | select total, id",
            "orders | where owner != \"anna\" | agg count()",
            "orders | where id in [1, 2, 3, 4, 5, 6] | select id, customer.name",
            "orders | where customer.name = \"c7\" or customer.name = \"c8\" | select id",
            "orders | where customer.owner = \"bob\" | select id, customer.region",
            "orders | where customer.name = null | agg count()",
            "orders | where code = \"k1\" or code = \"k3\" | select id",
            "orders | group owner | agg count()",
            "orders | group customer.name | agg count(), sum(total) | sort -count, name | take 9",
            "orders | group customer.region | agg count()",
            "orders | group product.name | agg max(total)",
            "orders | group month(at) | agg count()",
            "customers | agg count()",
            "customers | where has(orders) | select id, name",
            "customers | where not has(orders) or name = \"c9\" | agg count()",
            "customers | where name >= \"c5\" | sort -name | take 3 | select name",
            "products | where has(orders) | select id",
            "products | select id, name",
        ] {
            let query = query.replace("sort -count, name", "sort -count, customer.name");
            assert_eq!(all.answer(user, &query), seen.answer(user, &query), "{user}: {query}");
        }
    }
    let nobody = shop("roles-nobody", Some("zoe"));
    assert_eq!(all.ask("zoe", "orders | agg count()").unwrap(), "[[Int(0)]]");
    let query = "customers | where has(orders) | agg count()";
    assert_eq!(all.ask("zoe", query), nobody.ask("zoe", query));
}

#[test]
fn a_client_cannot_learn_about_other_records() {
    let shop = shop("roles-learn", None);
    let error = |query: &str| shop.ask("anna", query).unwrap_err();
    assert_eq!(error("secrets"), error("secret5").replace("secret5", "secrets"));
    assert!(!error("nothing").contains("secret"), "{}", error("nothing"));
    assert!(error("orders | select secret.name").starts_with("unknown collection"));
    assert!(error("orders | where owner = me()").contains("only in the rule"));

    let read = |user: &str| shop.0.db.read_as(Some(&access(user))).unwrap();
    let anna = read("anna");
    // 1 is of Bob, 4 of Anna.
    assert!(anna.get("orders", 1).unwrap().is_none() && anna.get("orders", 4).unwrap().is_some());
    assert!(anna.full_record("orders", 1).unwrap().is_none());
    assert!(anna.full_record("secrets", 1).is_err());
    assert!(anna.computed_values("orders", 1).unwrap().is_empty());
    let missing = |id| anna.file("orders", id, "scan").unwrap_err().to_string();
    assert_eq!(missing(1), missing(9999).replace("9999", "1"));
    let orders = anna.catalog().collection("orders").unwrap();
    assert!(!anna.sees_all(orders) && anna.count(orders).is_err() && anna.can_write());
    assert_eq!(anna.count(anna.catalog().collection("products").unwrap()).unwrap(), 5);
    let stats = anna.query("orders | where total = 7", &options()).unwrap().stats;
    assert!(stats.scanned == 0 && stats.plan.is_empty() && stats.elapsed.is_zero(), "{stats:?}");

    // A role that is gone, or that is not there yet, gives nothing.
    let other = Access { role: "boss".into(), user: "anna".into() };
    assert!(shop.0.db.read_as(Some(&other)).is_err());
}

#[test]
fn the_zone_of_a_query_does_not_change_the_rule() {
    let shop = shop("roles-zone", None);
    let mut writer = shop.0.db.write().unwrap();
    writer.set_roles(vec![role("read orders where date(at) = \"2026-03-02\"")]).unwrap();
    writer.commit().unwrap();
    let anna = shop.0.db.read_as(Some(&access("anna"))).unwrap();
    let ids = |zone: &str| {
        let options = QueryOptions { zone: Some(Zone::find(zone).unwrap()), ..options() };
        format!("{:?}", anna.query("orders | select id", &options).unwrap().rows)
    };
    assert_eq!(ids("UTC"), ids("Asia/Tokyo"));
    assert!(ids("UTC").len() > 20);
    assert!(!anna.can_write());
}

#[test]
fn a_client_writes_only_its_records() {
    let shop = shop("roles-write", None);
    let hidden = "orders has no record 1";
    let id = shop.insert("orders", json!({"owner": "anna", "total": 1, "customer": 2})).unwrap();
    assert_eq!(shop.update(id, json!({"total": 2})), Ok(()));
    let error = shop.insert("orders", json!({"owner": "bob"})).unwrap_err();
    assert!(error.contains("cannot write this record"), "{error}");
    assert!(shop.update(id, json!({"owner": "bob"})).unwrap_err().contains("cannot write"));
    assert_eq!(shop.update(1, json!({"owner": "anna"})).unwrap_err(), hidden);
    assert_eq!(shop.update(9999, json!({})).unwrap_err(), hidden.replace('1', "9999"));
    assert_eq!(shop.change("anna", |w| w.delete("orders", 1)).unwrap_err(), hidden);
    assert!(shop.insert("products", json!({"name": "x"})).unwrap_err().contains("cannot write"));
    assert!(shop.insert("secrets", json!({})).unwrap_err().starts_with("unknown collection"));

    // A hidden record and a missing one give the same error, also as the target of a link.
    // Customer 5 is of another person in the south, and nobody has the number 77.
    let link = |to: u64| shop.update(id, json!({"customer": to})).unwrap_err();
    assert_eq!(link(5).replace(" 5", " 77"), link(77));
    assert!(link(5).contains("does not exist"), "{}", link(5));
    assert!(shop.update(id, json!({"secret": 1})).unwrap_err().contains("cannot set 'secret'"));

    // The code k1 is in a record of Bob. The error does not say in which one.
    let error = shop.update(id, json!({"code": "k1"})).unwrap_err();
    assert_eq!(error, "another record has the same 'code'");
    assert!(shop.update(id, json!({"code": "k4"})).unwrap_err().contains("orders 4"));
    assert_eq!(shop.change("anna", move |w| w.delete("orders", id)), Ok(()));
}

/// The next id tells how many records there are, also the hidden ones.
#[test]
fn a_client_cannot_learn_the_next_id() {
    let shop = shop("roles-next-id", None);
    // The next order has the id 601. Nothing of this is saved.
    let order = |code: &str| object(json!({"owner": "anna", "total": 1, "code": code}));
    let try_with = |record: Map<String, Json>, work: &dyn Fn(&mut Writer<'_>) -> Tried| {
        let tried = shop.0.db.dry_run_for(&anna(), |_, writer| {
            writer.insert_json("orders", &record)?;
            work(writer)
        });
        let Err(lobster_core::Error::Input(error)) = tried else { panic!("{tried:?}") };
        format!("{} ({})", error.message, error.hint.unwrap_or_default())
    };
    let nothing = |_: &mut Writer<'_>| Ok(());
    // The computed field `less` is the total minus one. It fails in a dry run and in a write.
    let mut small = order("new");
    small.insert("total".into(), json!(i64::MIN));
    let start = "a new record of orders, the computed field 'less': ";
    let written = shop.insert("orders", Json::Object(small.clone())).unwrap_err();
    for error in [try_with(small, &nothing), written] {
        assert!(error.starts_with(start) && !error.contains("60"), "{error}");
    }
    let mut link = order("new");
    link.insert("customer".into(), json!(77));
    let errors = [
        (try_with(link, &nothing), "a new record of orders links to customers 77"),
        (try_with(order("k4"), &nothing), "orders 4 and a new record of orders have the same"),
        (
            try_with(order("new"), &|w| w.insert_json("orders", &order("new")).map(drop)),
            "two new records of orders have the same 'code'",
        ),
    ];
    for (error, start) in errors {
        assert!(error.starts_with(start) && !error.contains("60"), "{error}");
    }

    // A client that guesses the id gets the same as for one that does not exist.
    let same = |work: &dyn Fn(&mut Writer<'_>, u64) -> Tried| {
        let error = |id: u64| try_with(order("new"), &|writer| work(writer, id));
        assert_eq!(error(601), error(602).replace("602", "601"));
    };
    same(&|w, id| w.delete("orders", id));
    same(&|w, id| w.update_json("orders", id, &object(json!({"total": 2}))));
    same(&|w, id| w.is_same("orders", id, &object(json!({"total": 1}))).map(drop));
}

/// A client can guess the id for a link. A trigger can use the new record.
#[test]
fn a_new_record_is_not_a_target_until_it_is_saved() {
    let test = TestDb::new("roles-new-target");
    let mut writer = test.db.write().unwrap();
    let fields = vec![
        Field::new("owner", Type::String),
        Field::new("parent", Type::Link("docs".into())),
        Field::new("seen", Type::Bool),
    ];
    writer.create_collection("docs", fields).unwrap();
    let rule = "on insert do update docs where id = new.id set seen = true";
    writer.set_triggers("docs", vec![trigger(rule)]).unwrap();
    writer.set_roles(vec![role("write docs where owner = me()")]).unwrap();
    writer.commit().unwrap();
    let insert = |parent: Json| {
        let record = object(json!({"owner": "anna", "parent": parent}));
        test.db.change(move |writer| {
            writer.limit_to(&access("anna"))?;
            writer.insert_json("docs", &object(json!({"owner": "anna"})))?;
            writer.insert_json("docs", &record)
        })
    };
    assert_eq!(insert(Json::Null).unwrap(), 2);
    assert_eq!(insert(json!(2)).unwrap(), 4);
    // The first new record, the record itself, and one that does not exist.
    for id in [5, 6, 7] {
        let error = insert(json!(id)).unwrap_err().to_string();
        let start = format!("a new record of docs links to docs {id}, which does not exist (");
        assert!(error.starts_with(&start), "{error}");
    }
    assert_eq!(test.rows("docs | where seen = true | agg count()"), "[[4]]");
}

/// One trigger links to the new record, and another one deletes it.
#[test]
fn a_link_of_a_trigger_does_not_tell_the_next_id() {
    let test = TestDb::new("roles-link-of-trigger");
    let mut writer = test.db.write().unwrap();
    writer.create_collection("notes", vec![Field::new("text", Type::String)]).unwrap();
    let fields =
        vec![Field::new("name", Type::String), Field::new("last", Type::Link("notes".into()))];
    writer.create_collection("lists", fields).unwrap();
    writer.insert_json("lists", &object(json!({"name": "all"}))).unwrap();
    for _ in 0..40 {
        writer.insert_json("notes", &object(json!({"text": "old"}))).unwrap();
    }
    let link = Trigger {
        name: "link".into(),
        rule: "on insert do update lists where name = \"all\" set last = new.id".into(),
    };
    let remove = Trigger {
        name: "remove".into(),
        rule: "on insert do delete notes where id = new.id".into(),
    };
    writer.set_triggers("notes", vec![link, remove]).unwrap();
    writer.set_roles(vec![role("write notes; read lists")]).unwrap();
    writer.commit().unwrap();
    let saved = test.db.change(|writer| {
        writer.limit_to(&access("anna"))?;
        writer.insert_json("notes", &object(json!({"text": "new"})))
    });
    let error = saved.unwrap_err().to_string();
    assert!(error.starts_with("lists 1 links to a new record of notes that is deleted"), "{error}");
    assert!(!error.contains("41"), "{error}");
}

type Tried = lobster_core::Result<()>;

#[test]
fn a_client_with_a_role_cannot_do_the_work_of_the_owner() {
    let shop = shop("roles-owner", None);
    let mut writer = shop.0.db.write().unwrap();
    writer.set_history(Some(History { days: None })).unwrap();
    let rule = "every day at 09:00 do delete orders where total = 1";
    writer.set_schedules(vec![Schedule { name: "s".into(), rule: rule.into() }]).unwrap();
    writer.commit().unwrap();
    let denied = |change: fn(&mut Writer<'_>) -> lobster_core::Result<()>| {
        let error = shop.change("anna", change).unwrap_err();
        assert!(error.contains("a client with a role cannot"), "{error}");
    };
    denied(|w| w.set_roles(Vec::new()));
    denied(|w| w.set_history(None));
    denied(|w| w.create_index("orders", "at"));
    denied(|w| w.create_collection("mine", Vec::new()));
    denied(|w| w.set_triggers("orders", vec![trigger("on delete do delete secrets where id > 0")]));
    denied(|w| w.set_schedules(Vec::new()));
    denied(|w| w.set_zone(Zone::find("Asia/Tokyo").unwrap()));
    denied(|w| w.try_schedule("s").map(drop));
    denied(|w| w.undo(1).map(drop));
    denied(|w| w.purge("orders", 4));

    let anna = shop.0.db.read_as(Some(&access("anna"))).unwrap();
    assert!(anna.changes(None, 5).is_err() && anna.change(1).is_err());
    assert!(anna.changed_records(1, 5).is_err() && anna.record_history("orders", 4, 5).is_err());
    assert!(anna.query("orders as of change 1", &options()).is_err());
    assert!(anna.schedules(lobster_core::Timestamp::now()).unwrap().is_empty());
}

fn trigger(rule: &str) -> Trigger {
    Trigger { name: "t".into(), rule: rule.into() }
}

#[test]
fn a_trigger_has_the_rights_of_the_database_but_tells_nothing() {
    let shop = shop("roles-trigger", None);
    let set = |rule: &str| {
        let mut writer = shop.0.db.write().unwrap();
        writer.set_triggers("orders", vec![trigger(rule)]).unwrap();
        writer.commit().unwrap();
    };
    set("on insert do insert secrets { name: new.code }");
    shop.insert("orders", json!({"owner": "anna", "code": "new"})).unwrap();
    assert_eq!(shop.0.rows("secrets | where name = 'new' | agg count()"), "[[1]]");
    // The next change of another client in the same writer has no limits of an earlier one.
    set("on insert do update orders where owner = \"bob\" set total = total + 1");
    let error = shop.insert("orders", json!({"owner": "anna"})).unwrap_err();
    assert_eq!(error, "the trigger 't' of orders stopped this change");
    // A trigger takes the new record away, so the client does not see it any more.
    set("on insert do update orders where id = new.id set owner = \"bob\"");
    let seen = shop.0.db.dry_run_for(&anna(), |before, writer| {
        let id = writer.insert_json("orders", &object(json!({"owner": "anna"})))?;
        assert!(before.full_record("orders", 1)?.is_none());
        writer.full_record("orders", id)
    });
    assert!(seen.unwrap().is_none());
}

#[test]
fn an_error_after_a_trigger_does_not_name_hidden_data() {
    let shop = shop("roles-errors", None);
    let mut writer = shop.0.db.write().unwrap();
    let text = |name: &str| Field::new(name, Type::String);
    writer.create_collection("audit", vec![text("sign").unique()]).unwrap();
    let to = Field::new("secret", Type::Link("secrets".into()));
    writer.create_collection("notes", vec![to]).unwrap();
    writer.insert_json("notes", &object(json!({"secret": 1}))).unwrap();
    let rules = [
        "on insert do insert audit { sign: new.owner }",
        "on delete do delete secrets where id = 1",
    ];
    let triggers = rules.iter().zip(["a", "b"]);
    let triggers = triggers.map(|(rule, name)| Trigger { name: name.into(), ..trigger(rule) });
    writer.set_triggers("orders", triggers.collect()).unwrap();
    writer.commit().unwrap();

    let id = shop.insert("orders", json!({"owner": "anna"})).unwrap();
    let error = shop.insert("orders", json!({"owner": "anna"})).unwrap_err();
    assert_eq!(error, "another record has a value that only one can have");
    let error = shop.change("anna", move |w| w.delete("orders", id)).unwrap_err();
    assert_eq!(error, "a record that you cannot read links to a deleted record");
    // The names of the hidden collections are not in the schema that the client gets.
    let names = shop.change("anna", |w| {
        Ok(w.catalog().collections.iter().map(|c| c.name.clone()).collect::<Vec<_>>())
    });
    assert_eq!(names.unwrap(), ["customers", "products", "orders"]);
}

#[test]
fn a_client_cannot_stop_the_others() {
    let shop = shop("roles-others", None);
    // The highest id would leave no number for the next record.
    for id in [1, 700, (1_u64 << 63) - 2] {
        let error = shop.insert("orders", json!({"id": id, "owner": "anna"})).unwrap_err();
        assert!(error.contains("cannot choose the id"), "{error}");
    }
    let mut writer = shop.0.db.write().unwrap();
    // The calculation fails for the orders of Bob.
    let rule = "read orders where total * 10 > 500; read products; write customers";
    writer.set_roles(vec![role(rule)]).unwrap();
    writer.commit().unwrap();
    let count = shop.ask("anna", "orders | where owner = \"bob\" | agg count()");
    assert_eq!(count.unwrap(), "[[Int(0)]]");
    assert_ne!(shop.ask("anna", "orders | agg count()").unwrap(), "[[Int(0)]]");
    assert!(shop.ask("anna", "products | where has(orders)").is_ok());
}

#[test]
fn the_defaults_of_a_hidden_record_are_hidden() {
    let shop = shop("roles-defaults", None);
    let mut writer = shop.0.db.write().unwrap();
    let state = Field { default: Some("new".into()), ..Field::new("state", Type::String) };
    writer.create_collection("tasks", vec![Field::new("owner", Type::String), state]).unwrap();
    writer.set_roles(vec![role("write tasks where owner = me()")]).unwrap();
    writer.commit().unwrap();
    let defaults = |rule: &str| {
        let mut writer = shop.0.db.write().unwrap();
        writer.set_triggers("tasks", vec![trigger(rule)]).unwrap();
        writer.commit().unwrap();
        let change = |writer: &mut Writer<'_>| {
            let id = writer.insert_json("tasks", &object(json!({"owner": "anna"})))?;
            writer.defaults_of("tasks", id, |name| name == "owner")
        };
        shop.change("anna", change).unwrap().len()
    };
    assert_eq!(defaults("on delete do delete orders where id = 1"), 1);
    assert_eq!(defaults("on insert do update tasks where id = new.id set owner = \"bob\""), 0);
    assert_eq!(defaults("on insert do delete tasks where id = new.id"), 0);
}

#[test]
fn a_file_belongs_to_its_record() {
    let shop = shop("roles-file", None);
    let file = File::new("a.txt", None, *b"for Bob").unwrap();
    let mut writer = shop.0.db.write().unwrap();
    let field = writer.catalog().collection("orders").unwrap().field("scan").unwrap();
    writer.update("orders", 1, &[(field, Value::File(Box::new(file)))]).unwrap();
    writer.commit().unwrap();
    let read =
        |user: &str| shop.0.db.read_as(Some(&access(user))).unwrap().file("orders", 1, "scan");
    assert!(read("anna").is_err());
    assert_eq!(read("bob").unwrap().name(), "a.txt");
}

#[test]
fn a_wrong_rule_is_refused() {
    let shop = shop("roles-rule", None);
    let error = |rule: &str| {
        let mut writer = shop.0.db.write().unwrap();
        writer.set_roles(vec![role(rule)]).unwrap_err().to_string()
    };
    for (rule, part) in [
        ("", "'read' or 'write'"),
        ("read nothing", "unknown collection"),
        ("read orders where customer.owner = me()", "another record"),
        ("read orders where total = me()", "the role 'sales'"),
        ("read orders where total", "not a condition"),
        ("read orders where total = 1, products", "';' after a condition"),
        ("read orders; read orders where total = 1", "two times"),
        ("read orders\nwrite orders", "the text is wrong"),
        ("read orders where me(1) = \"a\"", "me"),
    ] {
        assert!(error(rule).contains(part), "{rule}: {}", error(rule));
    }
    let mut writer = shop.0.db.write().unwrap();
    let admin = Role { name: "admin".into(), rule: "read orders".into() };
    assert!(writer.set_roles(vec![admin]).is_err());
    assert!(writer.set_roles(vec![role(SALES), role(SALES)]).is_err());
    // A role follows the schema: this change would make its rule wrong.
    let choices = ["anna".to_owned(), "bob".to_owned(), "eve".to_owned()];
    writer.set_choices("orders", "owner", &choices, &Default::default()).unwrap();
    assert!(writer.commit().unwrap_err().to_string().contains("the role 'sales'"));
    shop.0.db.check().unwrap();
}

/// The databases differ only in the values of records that the client cannot see.
#[test]
fn the_values_of_hidden_records_change_nothing_in_an_answer() {
    let make = |name: &str, hidden: &str, count: u64| {
        let shop = shop(name, None);
        let mut writer = shop.0.db.write().unwrap();
        for i in 0..count {
            let record = json!({ "owner": "bob", "code": format!("{hidden}{i}"), "total": i });
            writer.insert_json("orders", &object(record)).unwrap();
        }
        writer.commit().unwrap();
        shop
    };
    let (one, other) = (make("roles-hidden-1", "x", 5), make("roles-hidden-2", "secret", 900));
    for query in [
        "orders",
        "orders | agg count()",
        "orders | where code = \"secret1\" | select id",
        "orders | where code starts_with \"s\" | agg count()",
        "orders | sort -total | take 3",
        "orders | where total > 40 | group owner | agg count(), max(total)",
        "customers | where has(orders) | select id",
        "products | where not has(orders)",
        "orders | where nothing = 1",
    ] {
        assert_eq!(one.answer("anna", query), other.answer("anna", query), "{query}");
    }
}

#[test]
fn only_the_owner_changes_what_a_role_shows() {
    let test = TestDb::new("roles-guard");
    let mut writer = test.db.write().unwrap();
    let fields = json!([
        { "name": "private", "type": "bool" },
        { "name": "kind", "type": "choice [low, high]" },
        { "name": "price", "type": "decimal" },
        { "name": "free", "type": "decimal" }
    ]);
    writer.create_collection("notes", serde_json::from_value(fields).unwrap()).unwrap();
    let computed = |name: &str, expression: &str| Computed {
        name: name.into(),
        expression: expression.into(),
    };
    let own = vec![computed("open", "not private"), computed("more", "price + 1")];
    writer.set_computed("notes", own.clone()).unwrap();
    writer.insert_json("notes", &object(json!({ "private": true }))).unwrap();
    writer
        .set_roles(vec![role("read notes where open and kind < \"high\" and price > 0")])
        .unwrap();
    writer.commit().unwrap();

    type Change = Box<dyn Fn(&mut Writer<'_>) -> lobster_core::Result<()> + Send>;
    let wrong: Vec<(&str, Change)> = vec![
        ("'open'", {
            let new = vec![computed("open", "true"), own[1].clone()];
            Box::new(move |w| w.set_computed("notes", new.clone()))
        }),
        // Through the formula of the computed field, and for each other part of the condition.
        ("'kind'", {
            let choices = ["high".to_owned(), "low".to_owned()];
            Box::new(move |w| w.set_choices("notes", "kind", &choices, &Default::default()))
        }),
        ("'price'", Box::new(|w| w.set_currency("notes", "price", "EUR"))),
        ("the time zone", Box::new(|w| w.set_zone(Zone::find("Asia/Tokyo")?))),
        ("the roles", Box::new(|w| w.set_roles(vec![role("read notes")]))),
    ];
    for (what, change) in wrong {
        let change = std::sync::Arc::new(std::sync::Mutex::new(change));
        let run = |is_owner: bool| {
            let change = std::sync::Arc::clone(&change);
            test.db.change(move |writer| {
                if !is_owner {
                    writer.keep_roles();
                }
                change.lock().unwrap()(writer)
            })
        };
        let lobster_core::Error::Input(error) = run(false).unwrap_err() else { panic!("{what}") };
        assert_eq!(error.code, lobster_core::ErrorCode::NotAllowed);
        assert!(error.message.contains(what), "{what}: {error}");
    }
    // The other parts of the schema are free.
    test.db
        .change(move |writer| {
            writer.keep_roles();
            let more = vec![own[0].clone(), computed("more", "price + 2"), computed("new", "free")];
            writer.set_computed("notes", more)?;
            writer.set_currency("notes", "free", "EUR")?;
            writer.create_index("notes", "price")
        })
        .unwrap();
    let access = Access { role: "sales".into(), user: "anna".into() };
    let view = test.db.read_as(Some(&access)).unwrap();
    assert!(view.query("notes", &options()).unwrap().rows.is_empty());
}
