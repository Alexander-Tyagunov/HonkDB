//! An index must change only the speed of a query. This test runs random queries
//! on two databases with the same records, one with indexes and one without.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use common::TestDb;
use lobster_core::{Field, Type};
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

fn fill(name: &str, index: bool) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    let types = [
        ("n", Type::Int),
        ("price", Type::Decimal),
        ("ratio", Type::Float),
        ("word", Type::String),
        ("day", Type::Date),
        ("at", Type::Timestamp),
    ];
    let fields = types.map(|(name, ty)| {
        let field = Field::new(name, ty);
        if index { field.indexed() } else { field }
    });
    writer.create_collection("t", fields.to_vec()).unwrap();
    let mut rng = Rng(7);
    for _ in 0..1000 {
        let mut record = json!({
            "n": rng.below(60) as i64 - 30,
            "price": format!("{}.{}", rng.below(50), rng.below(4) * 25),
            "ratio": rng.below(40) as f64 / 8.0 - 2.0,
            "word": rng.pick(&["", "a", "ab", "abc", "b", "zoo", "ab\u{0}x"]),
            "day": format!("2024-{:02}-{:02}", rng.below(12) + 1, rng.below(28) + 1),
            "at": format!("2024-01-{:02}T{:02}:00:00Z", rng.below(28) + 1, rng.below(24)),
        });
        for field in ["n", "price", "ratio", "word", "day", "at"] {
            if rng.below(12) == 0 {
                record[field] = Value::Null;
            }
        }
        writer.insert_json("t", record.as_object().unwrap()).unwrap();
    }
    writer.commit().unwrap();
    test
}

fn literal(rng: &mut Rng, field: &str) -> String {
    if rng.below(15) == 0 {
        return "null".to_owned();
    }
    match field {
        "id" => (rng.below(1100) as i64 - 50).to_string(),
        "n" => rng.pick(&["-31", "-5", "0", "7", "29", "100", "7.5", "7.0"]).to_owned(),
        "price" => rng.pick(&["-1", "0", "12.25", "12.3", "49.75", "20"]).to_owned(),
        "ratio" => rng.pick(&["-2", "0", "0.125", "1.5", "2.9", "9"]).to_owned(),
        "word" => rng.pick(&["\"\"", "\"a\"", "\"ab\"", "\"abd\"", "\"zz\""]).to_owned(),
        _ => rng.pick(&["\"2024-01-15\"", "\"2024-06-01\"", "\"2024-01-15T12:00:00Z\""]).to_owned(),
    }
}

fn condition(rng: &mut Rng) -> String {
    let field = rng.pick(&["id", "n", "price", "ratio", "word", "day", "at"]);
    let value = literal(rng, field);
    match rng.below(12) {
        0 => format!("{field} in [{value}, {}, {value}]", literal(rng, field)),
        1 if field == "word" => format!("word starts_with {}", rng.pick(&["\"\"", "\"ab\""])),
        2 => format!("{value} < {field}"),
        3 => format!("not {field} = {value}"),
        4 => format!("({field} = {value} or n = 3)"),
        _ => format!("{field} {} {value}", rng.pick(&["=", "!=", "<", "<=", ">", ">="])),
    }
}

#[test]
fn an_index_does_not_change_the_result() {
    let (plain, indexed) = (fill("plain", false), fill("indexed", true));
    let mut rng = Rng(42);
    let mut index_plans = 0;
    for _ in 0..1500 {
        let conditions: Vec<_> = (0..1 + rng.below(3)).map(|_| condition(&mut rng)).collect();
        let filter = conditions.join(" and ");
        let field = rng.pick(&["id", "n", "price", "ratio", "word", "day", "at"]);
        let minus = rng.pick(&["", "-"]);
        let limit = [5, 100, 1100][rng.below(3) as usize];
        let skip = rng.below(limit);
        for query in [
            format!("t | where {filter} | sort id"),
            // Equal sort values have no fixed order, so compare only the sort column.
            format!("t | where {filter} | sort {minus}{field} | take 7 | select {field}"),
            format!("t | sort {minus}{field} | skip {skip} | take 5 | select {field}"),
            format!("t | where {filter} | sort {minus}id | skip {skip} | take 5"),
            format!("t | where {filter} | agg count(), sum(n)"),
        ] {
            let found = indexed.query(&query);
            assert_eq!(found.rows, plain.query(&query).rows, "{query}\n{}", found.stats.plan);
            index_plans += u32::from(found.stats.plan.starts_with("index"));
        }
    }
    assert!(index_plans > 1000, "the planner used an index only {index_plans} times");
}
