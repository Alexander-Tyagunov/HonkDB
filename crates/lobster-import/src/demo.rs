//! A demo shop: customers, products, orders and items.

use lobster_core::{Database, Date, Field, Result, Type, Value, Zone};

const CUSTOMERS: u64 = 5_000;
const PRODUCTS: u64 = 500;
const ORDERS: u64 = 31_500;
const DAYS: u64 = 730;
/// The newest orders, from about ten days. A fixed number gives the same shop on each day.
const RECENT: u64 = 937;

const FIRST: [&str; 12] =
    ["Ada", "Bo", "Carla", "Dan", "Elif", "Finn", "Grace", "Hugo", "Ines", "Jun", "Kofi", "Lena"];
const LAST: [&str; 10] =
    ["Berg", "Costa", "Diaz", "Evans", "Fischer", "Garcia", "Hansen", "Ito", "Jones", "Kaya"];
/// A country with more places here has more customers.
const COUNTRIES: [&str; 17] = [
    "US", "US", "US", "US", "US", "DE", "DE", "DE", "UK", "UK", "UK", "FR", "FR", "SE", "ES", "JP",
    "BR",
];
/// A category with its lowest price in cents and the number of steps of 50 cents above it.
const CATEGORIES: [(&str, u64, u64); 5] = [
    ("kitchen", 899, 60),
    ("garden", 1_499, 110),
    ("office", 2_999, 220),
    ("toys", 499, 40),
    ("sport", 1_299, 130),
];
const NOUNS: [&str; 8] = ["Lamp", "Chair", "Mug", "Ball", "Knife", "Desk", "Pot", "Kite"];
const COLORS: [&str; 6] = ["Red", "Blue", "Green", "Black", "White", "Orange"];
/// The status of an order that is a few days old, and of an older order.
const NEW: [&str; 10] =
    ["open", "open", "open", "open", "open", "paid", "paid", "paid", "paid", "shipped"];
const OLD: [&str; 20] = [
    "paid", "paid", "paid", "paid", "paid", "shipped", "shipped", "shipped", "shipped", "shipped",
    "shipped", "shipped", "shipped", "shipped", "shipped", "shipped", "shipped", "open",
    "refunded", "refunded",
];
/// The steps of an order, in their order.
const STATUS: &str = "choice [open, paid, shipped, refunded]";
/// The orders in each month, in percent of a usual month. People buy more before the holidays.
const SEASON: [u64; 12] = [78, 80, 92, 98, 104, 100, 86, 82, 98, 108, 148, 172];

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

/// Makes a decimal from cents.
fn cents(cents: u64) -> Value<'static> {
    let text = format!("{}.{:02}", cents / 100, cents % 100);
    Value::Decimal(text.parse().expect("digits with a point are a valid decimal"))
}

fn text(value: impl Into<String>) -> Value<'static> {
    Value::Str(value.into().into())
}

/// The number of days before today for each order, from old to new.
///
/// The shop grows, sells more before the holidays and less on Sundays.
fn order_days(today: Date) -> Vec<u64> {
    let weight = |before: u64| {
        let Some(date) = today.minus_days(before as i64) else { return 0 };
        // 1970-01-01, day 0, was a Thursday.
        let is_sunday = (date.days() + 4).rem_euclid(7) == 0;
        let growth = 100 + 90 * (DAYS - before) / DAYS;
        SEASON[date.parts().1 as usize - 1] * growth * if is_sunday { 6 } else { 10 }
    };
    let all: u64 = (0..=DAYS).map(weight).sum();
    let mut days = Vec::with_capacity(ORDERS as usize);
    let mut sum = 0;
    for before in (0..=DAYS).rev() {
        sum += weight(before);
        days.resize((ORDERS * sum / all) as usize, before);
    }
    days
}

/// Fills an empty database with about 100,000 records, and returns their number.
///
/// The orders end today, so queries with `today()` find some of them.
pub fn fill(db: &Database) -> Result<u64> {
    let mut rng = Rng(0x10B5_7E12);
    let today = db.read()?.catalog().zone()?.today();
    let day_before = |days: u64| today.minus_days(days as i64).map_or(Value::Null, Value::Date);

    let mut w = db.write()?;
    w.sign("demo", None);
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
    let steps: Type = STATUS.parse()?;
    w.create_collection(
        "orders",
        vec![
            Field::new("customer", link("customers")),
            Field::new("status", steps.clone()).indexed(),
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
        let since = day_before(DAYS + rng.below(1000));
        let country = text(rng.pick(&COUNTRIES));
        w.insert(
            "customers",
            None,
            &[text(format!("{first} {last}")), text(email), country, since],
        )?;
    }
    let mut prices = Vec::new();
    for _ in 0..PRODUCTS {
        let (category, lowest, steps) = CATEGORIES[rng.below(CATEGORIES.len() as u64) as usize];
        let price = lowest + rng.below(steps) * 50;
        prices.push(price);
        let name = format!("{} {}", rng.pick(&COLORS), rng.pick(&NOUNS));
        w.insert("products", None, &[text(name), text(category), cents(price)])?;
    }
    let mut items = 0;
    for (i, before) in (0..ORDERS).zip(order_days(today)) {
        // The lower of two random numbers: some products sell much more than others.
        let mut product = || rng.below(PRODUCTS).min(rng.below(PRODUCTS));
        let products = [product(), product(), product()];
        let count = 1 + rng.below(3) as usize;
        let lines: Vec<(u64, u64)> =
            products[..count].iter().map(|product| (*product, 1 + rng.below(4))).collect();
        let total = lines.iter().map(|(p, quantity)| prices[*p as usize] * quantity).sum();
        let note = if rng.below(10) == 0 { text("gift wrap") } else { Value::Null };
        let customer = Value::Int(1 + rng.below(CUSTOMERS) as i64);
        // Later orders have higher ids, as in a real shop.
        let placed = day_before(before);
        // Both use one random number, so the other values do not depend on it.
        let is_recent = i >= ORDERS - RECENT;
        let status = if is_recent { rng.pick(&NEW) } else { rng.pick(&OLD) };
        let status = Value::from_text(status, &steps, Zone::UTC)?;
        let order = w.insert("orders", None, &[customer, status, placed, cents(total), note])?;
        for (product, quantity) in lines {
            let link = |id: u64| Value::Int(id as i64);
            let price = cents(prices[product as usize]);
            w.insert("items", None, &[link(order), link(product + 1), link(quantity), price])?;
            items += 1;
        }
    }
    w.commit()?;
    Ok(CUSTOMERS + PRODUCTS + ORDERS + items)
}
