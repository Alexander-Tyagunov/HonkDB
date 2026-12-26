//! Queries over links and counts from an index must give the same rows as a simple scan.
//!
//! The condition `or id < 0` is never true, but no index can use it. A query with it is thus the
//! simple scan that the other paths must agree with.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, QueryOptions, Type};
use serde_json::{Value, json};

struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16) % limit
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[self.below(options.len() as u64) as usize]
    }
}

const USERS: u64 = 400;
const ORDERS: u64 = 4000;

/// Users 301 to 400 have no order, and each 20th order has no user.
fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let link = |to: &str| Type::Link(to.to_owned());
    let cities = vec![Field::new("name", Type::String), Field::new("size", Type::Int)];
    writer.create_collection("cities", cities).unwrap();
    let users = vec![
        Field::new("email", Type::String).indexed(),
        Field::new("country", Type::String),
        Field::new("age", Type::Int),
        Field::new("city", link("cities")),
        Field::new("friend", link("users")),
    ];
    writer.create_collection("users", users).unwrap();
    let orders = vec![
        Field::new("user", link("users")),
        Field::new("status", Type::String).indexed(),
        Field::new("total", Type::Int),
        Field::new("rating", Type::Float).indexed(),
    ];
    writer.create_collection("orders", orders).unwrap();
    let mut rng = Rng(11);
    let mut insert = |to: &str, record: Value| {
        writer.insert_json(to, record.as_object().unwrap()).unwrap();
    };
    for i in 1..=20 {
        insert("cities", json!({ "name": format!("city {i}"), "size": i % 4 }));
    }
    for i in 1..=USERS {
        let mut user = json!({ "email": format!("u{i}@x.org"), "age": rng.below(60) });
        user["country"] = match rng.below(6) {
            0 => Value::Null,
            n => json!(["DE", "US", "FR", "PL", ""][n as usize - 1]),
        };
        user["city"] = if rng.below(8) == 0 { Value::Null } else { json!(rng.below(20) + 1) };
        user["friend"] = if i < 10 { Value::Null } else { json!(rng.below(i - 1) + 1) };
        insert("users", user);
    }
    for i in 1..=ORDERS {
        let user = if i % 20 == 0 { Value::Null } else { json!(rng.below(300) + 1) };
        let status = match rng.below(20) {
            0 => Value::Null,
            1 => json!("refunded"),
            2 | 3 => json!("open"),
            _ => json!("paid"),
        };
        let rating = if i % 7 == 0 { Value::Null } else { json!(rng.below(5) as f64 / 2.0) };
        insert(
            "orders",
            json!({ "user": user, "status": status, "total": rng.below(100), "rating": rating }),
        );
    }
    writer.commit().unwrap();
    test
}

fn condition(rng: &mut Rng) -> String {
    match rng.below(14) {
        0 => format!("user.email = \"u{}@x.org\"", rng.below(420)),
        1 => format!("user.country = \"{}\"", rng.pick(&["DE", "US", "", "XX"])),
        2 => format!("user.country {} null", rng.pick(&["=", "!="])),
        3 => format!("user.age {} {}", rng.pick(&["<", ">", "=", "!="]), rng.below(60)),
        4 => format!("user.city.size = {}", rng.below(5)),
        5 => format!("user.friend.email = \"u{}@x.org\"", rng.below(40)),
        6 => format!("user.friend.city.name = \"city {}\"", rng.below(22)),
        7 => format!("not user.age > {}", rng.below(60)),
        8 => format!("(user.age = {} or user.email starts_with \"u1\")", rng.below(60)),
        9 => format!("user {} {}", rng.pick(&["=", "!=", ">"]), rng.pick(&["null", "7", "250"])),
        10 => format!("user.age in [{}, null, 3]", rng.below(60)),
        11 => format!("user.age + 1 = {}", rng.below(60)),
        12 => format!("rating {} {}", rng.pick(&["=", "!=", "<"]), rng.pick(&["null", "0.5"])),
        _ => format!("status {} {}", rng.pick(&["=", "!="]), rng.pick(&["\"open\"", "null"])),
    }
}

#[test]
fn each_path_gives_the_rows_of_a_scan() {
    let shop = shop("paths");
    let mut rng = Rng(5);
    let (mut from_link, mut counts) = (0, 0);
    for _ in 0..400 {
        let conditions: Vec<_> = (0..1 + rng.below(2)).map(|_| condition(&mut rng)).collect();
        let filter = conditions.join(" and ");
        for rest in [
            "sort id",
            "agg count()",
            "agg n = count(), m = count() | where n > 5",
            "group status | agg n = count()",
            "group rating | agg count() | sort -count, rating | take 2",
            "group user | agg n = count() | where n > 3",
            "agg count(), sum(total), min(user)",
        ] {
            let fast = shop.query(&format!("orders | where {filter} | {rest}"));
            let slow = shop.query(&format!("orders | where ({filter}) or id < 0 | {rest}"));
            assert!(slow.stats.plan.starts_with("scan orders, then"), "{}", slow.stats.plan);
            assert_eq!(fast.rows, slow.rows, "{filter} | {rest}\n{}", fast.stats.plan);
            from_link += u32::from(fast.stats.plan.contains(" from ("));
            counts += u32::from(fast.stats.plan.starts_with("count "));
        }
        // A limit without a sort can return other rows, but the same number of correct rows.
        let limited = shop.query(&format!("orders | where {filter} | take 9 | select id"));
        let all = shop.query(&format!("orders | where ({filter}) or id < 0 | select id"));
        assert_eq!(limited.rows.len(), all.rows.len().min(9), "{filter}");
        assert!(limited.rows.iter().all(|row| all.rows.contains(row)), "{filter}");
    }
    assert!(from_link > 300 && counts > 300, "{from_link} from a link, {counts} counts");
}

#[test]
fn counts_without_a_filter_agree() {
    let shop = shop("counts");
    for (rest, plan) in [
        ("agg count()", "count scan orders"),
        ("group status | agg n = count(), again = count()", "count index orders.status"),
        ("group rating | agg count()", "count index orders.rating"),
        ("group user | agg count() | sort -count, user | take 3", "count index orders.user"),
    ] {
        let fast = shop.query(&format!("orders | {rest}"));
        assert_eq!(fast.stats.plan, plan);
        let slow = shop.query(&format!("orders | where id > 0 or id < 0 | {rest}"));
        assert_eq!(fast.rows, slow.rows, "{rest}");
    }
    let one = QueryOptions { max_rows: 1, ..QueryOptions::default() };
    let result = shop.db.query("orders | group status | agg count()", &one).unwrap();
    assert!(result.rows.len() == 1 && result.stats.truncated);
}

#[test]
fn has_finds_records_with_and_without_links() {
    let shop = shop("has");
    let buyers = shop.rows("orders | where user != null | group user | agg count() | select user");
    assert_eq!(shop.rows("users | where has(orders) | select id"), buyers);
    let numbers = |text: &str| shop.rows(text);
    let with = shop.query("users | where has(orders)").rows.len();
    let without = shop.query("users | where not has(orders)").rows.len();
    assert_eq!(with + without, USERS as usize);
    assert!(without >= 100, "{without}");
    assert_eq!(numbers("users | where id > 300 and has(orders) | agg count()"), "[[0]]");
    let groups = format!("[[false,{without}],[true,{with}]]");
    assert_eq!(numbers("users | group buyer = has(orders) | agg count()"), groups);
    // It also works after a sort, and for links from a collection to itself.
    assert_eq!(numbers("users | sort -id | where has(orders.user) | agg count()"), {
        format!("[[{with}]]")
    });
    let friends = shop.query("users | where friend != null | group friend | agg count()");
    let has = shop.query("users | where has(users)");
    assert_eq!(has.rows.len(), friends.rows.len());
    assert_eq!(has.stats.plan, "scan users, then filter, has() in index users.friend");
}

#[test]
fn has_explains_its_errors() {
    let shop = shop("has-errors");
    let mut writer = shop.db.write().unwrap();
    let user = || Type::Link("users".to_owned());
    let gifts = vec![Field::new("giver", user()), Field::new("taker", user())];
    writer.create_collection("gifts", gifts).unwrap();
    writer.commit().unwrap();
    for (query, part) in [
        ("users | where has(gifts)", "has(gifts.giver)"),
        ("users | where has(gifts.taker) | agg count()", ""),
        ("users | where has(cities)", "cities have no link to users"),
        ("users | where has(orders.total)", "'orders.total' is not a link to users"),
        ("users | where has(order)", "did you mean 'orders'?"),
        ("users | where has(email)", "email != null"),
        ("users | where has()", "needs the name of a collection"),
        ("users | where has(\"orders\")", "needs the name of a collection"),
        ("users | select id | where has(orders)", "only before select and agg"),
    ] {
        match shop.db.query(query, &QueryOptions::default()) {
            Ok(_) => assert!(part.is_empty(), "{query}"),
            Err(error) => {
                let lobster_core::Error::Input(error) = error else { panic!("{error}") };
                let text = format!("{error} {:?}", error.hint);
                assert!(!part.is_empty() && text.contains(part), "{query}: {text}");
            }
        }
    }
}

#[test]
fn a_search_over_a_link_obeys_the_limits() {
    let shop = shop("link-limits");
    let query = "orders | where user.age < 30 | agg count()";
    let free = shop.query(query);
    assert!(free.stats.plan.contains(" from ("), "{}", free.stats.plan);
    // The ids do not fit, so the scan gives the result.
    let small = QueryOptions { max_memory: 2000, ..QueryOptions::default() };
    let limited = shop.db.query(query, &small).unwrap();
    assert_eq!(limited.stats.plan, "scan orders, then filter");
    assert_eq!(limited.rows, free.rows);
    let none = QueryOptions { timeout: Some(std::time::Duration::ZERO), ..QueryOptions::default() };
    assert!(shop.db.query(query, &none).is_err());
}

#[test]
fn a_result_names_the_fields_that_it_shows() {
    let shop = shop("source");
    for (query, expected) in [
        ("orders | select id, user, mail = user.email, user.age", "id user - -"),
        ("orders | where user.age < 30 | sort -id | take 1 | select number = id", "id"),
        ("orders | select n = id, twice = id * 2 | select twice, n, m = n", "- id id"),
        // The name of a column can be the name of another field.
        ("orders | select id, user = id * 2 | select user, id", "- id"),
        ("orders | select id, user.age | select user.age", "-"),
    ] {
        let source = shop.query(query).source.unwrap();
        assert_eq!(source.collection, "orders");
        let fields: Vec<_> = source.fields.iter().map(|it| it.as_deref().unwrap_or("-")).collect();
        assert_eq!(fields.join(" "), expected, "{query}");
    }
    let all = shop.query("orders");
    let names: Vec<_> = all.columns.iter().map(|it| Some(it.name.clone())).collect();
    assert_eq!(all.source.unwrap().fields, names);
    for query in ["orders | agg count()", "orders | group user | agg count() | select user"] {
        assert_eq!(shop.query(query).source, None, "{query}");
    }
}
