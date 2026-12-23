//! A demo shop: customers, products, orders and items.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use lobster_core::{Database, Date, Decimal, Field, Type, Value};

const CUSTOMERS: u64 = 5_000;
const PRODUCTS: u64 = 500;
const ORDERS: u64 = 31_500;
const DAYS: u64 = 730;

const FIRST: [&str; 12] =
    ["Ada", "Bo", "Carla", "Dan", "Elif", "Finn", "Grace", "Hugo", "Ines", "Jun", "Kofi", "Lena"];
const LAST: [&str; 10] =
    ["Berg", "Costa", "Diaz", "Evans", "Fischer", "Garcia", "Hansen", "Ito", "Jones", "Kaya"];
const COUNTRIES: [&str; 8] = ["US", "DE", "FR", "UK", "SE", "ES", "JP", "BR"];
const CATEGORIES: [&str; 5] = ["kitchen", "garden", "office", "toys", "sport"];
const NOUNS: [&str; 8] = ["Lamp", "Chair", "Mug", "Ball", "Knife", "Desk", "Pot", "Kite"];
const COLORS: [&str; 6] = ["Red", "Blue", "Green", "Black", "White", "Orange"];
const STATUSES: [&str; 10] = [
    "paid", "paid", "paid", "shipped", "shipped", "shipped", "shipped", "shipped", "open",
    "refunded",
];

/// xorshift64*. The fixed seed gives each user the same shop.
struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16) % limit
    }

    fn pick(&mut self, options: &[&'static str]) -> &'static str {
        options[self.below(options.len() as u64) as usize]
    }
}

fn cents(cents: u64) -> Result<Value<'static>> {
    let text = format!("{}.{:02}", cents / 100, cents % 100);
    let value: Decimal = text.parse().ok().context("a price is a valid decimal")?;
    Ok(Value::Decimal(value))
}

fn text(value: impl Into<String>) -> Value<'static> {
    Value::Str(value.into().into())
}

pub fn run(db: &Database, path: &Path) -> Result<()> {
    let start = Instant::now();
    let mut rng = Rng(0x10B5_7E12);
    // The days end today, so queries with today() find orders.
    let today = Date::today();
    let first_day = Value::Date(today).to_string();
    let day_before = |days: u64| -> Result<Value<'static>> {
        let date = today.minus_days(days as i64).context("the clock of this computer is wrong")?;
        Ok(Value::Date(date))
    };

    let mut w = db.write()?;
    let link = |target: &str| Type::Link(target.to_owned());
    w.create_collection(
        "customers",
        vec![
            Field::new("name", Type::String),
            Field::new("email", Type::String).indexed(),
            Field::new("country", Type::String).indexed(),
            Field::new("since", Type::Date),
        ],
    )?;
    w.create_collection(
        "products",
        vec![
            Field::new("name", Type::String),
            Field::new("category", Type::String).indexed(),
            Field::new("price", Type::Decimal),
        ],
    )?;
    w.create_collection(
        "orders",
        vec![
            Field::new("customer", link("customers")),
            Field::new("status", Type::String).indexed(),
            Field::new("placed", Type::Date).indexed(),
            Field::new("total", Type::Decimal).indexed(),
            Field::new("note", Type::String),
        ],
    )?;
    w.create_collection(
        "items",
        vec![
            Field::new("order", link("orders")),
            Field::new("product", link("products")),
            Field::new("quantity", Type::Int),
            Field::new("price", Type::Decimal),
        ],
    )?;

    for i in 1..=CUSTOMERS {
        let (first, last) = (rng.pick(&FIRST), rng.pick(&LAST));
        let email = format!("{}.{}{i}@example.com", first.to_lowercase(), last.to_lowercase());
        let since = day_before(DAYS + rng.below(1000))?;
        let country = text(rng.pick(&COUNTRIES));
        w.insert(
            "customers",
            None,
            &[text(format!("{first} {last}")), text(email), country, since],
        )?;
    }
    let mut prices = Vec::new();
    for _ in 0..PRODUCTS {
        let price = 199 + rng.below(200) * 50;
        prices.push(price);
        let name = format!("{} {}", rng.pick(&COLORS), rng.pick(&NOUNS));
        w.insert("products", None, &[text(name), text(rng.pick(&CATEGORIES)), cents(price)?])?;
    }
    let mut items = 0;
    for i in 1..=ORDERS {
        let lines: Vec<(u64, u64)> =
            (0..1 + rng.below(3)).map(|_| (rng.below(PRODUCTS), 1 + rng.below(4))).collect();
        let total = lines.iter().map(|(p, quantity)| prices[*p as usize] * quantity).sum();
        let note = if rng.below(10) == 0 { text("gift wrap") } else { Value::Null };
        let customer = Value::Int(1 + rng.below(CUSTOMERS) as i64);
        // Later orders have higher ids, as in a real shop.
        let placed = day_before(DAYS - DAYS * i / ORDERS)?;
        let status = text(rng.pick(&STATUSES));
        let order = w.insert("orders", None, &[customer, status, placed, cents(total)?, note])?;
        for (product, quantity) in lines {
            let link = |id: u64| Value::Int(id as i64);
            let price = cents(prices[product as usize])?;
            w.insert("items", None, &[link(order), link(product + 1), link(quantity), price])?;
            items += 1;
        }
    }
    w.commit()?;

    let records = CUSTOMERS + PRODUCTS + ORDERS + items;
    let path = path.display();
    println!("created {path} with {records} records in {:.2} s", start.elapsed().as_secs_f64());
    println!("the last orders are from {first_day}. Try:");
    println!(
        "  lobster query {path} 'orders | sort -total | take 3 | select id, customer.name, total'"
    );
    println!("  lobster shell {path}");
    Ok(())
}
