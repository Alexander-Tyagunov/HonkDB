//! Works with a file that is much larger than the memory.
//!
//! `cargo run --release -p lobster-core --example large -- large.lobster 10`
//!
//! The number is the size in GB. Run it in a container with little memory. It keeps the file, and a
//! second run only opens it.

use std::fs;
use std::path::Path;
use std::time::Instant;

use lobster_core::{Database, Error, Field, QueryOptions, Result, StoreError, Type, Value};

const BATCH: u64 = 20_000;
const CUSTOMERS: u64 = 5_000;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "large.lobster".to_owned());
    let size = args.next().and_then(|text| text.parse::<u64>().ok()).unwrap_or(1) << 30;
    if !Path::new(&path).exists() {
        fill(&path, size)?;
    }

    let start = Instant::now();
    let db = Database::open(&path)?;
    println!("open: {:.2?}", start.elapsed());

    let snapshot = db.read()?;
    let records = snapshot.count(snapshot.catalog().collection("letters")?)?;
    let mut id = 1;
    let start = Instant::now();
    for _ in 0..10_000 {
        id = (id * 48_271 + 11) % records + 1;
        assert!(snapshot.get("letters", id)?.is_some(), "record {id} is missing");
    }
    println!("{records} records, a random read: {:.2?}", start.elapsed() / 10_000);
    drop(snapshot);

    for text in [
        "letters | where customer = 77 | agg count()",
        "letters | group customer | agg n = count() | take 1",
        "letters | sort -n | take 3 | select id, n",
        "letters | sort text | select id, text",
    ] {
        let start = Instant::now();
        // The last query wants more than the memory. An error is good, the end of the program is not.
        let options = QueryOptions { max_memory: 256 << 20, ..Default::default() };
        match db.query(text, &options) {
            Ok(result) => println!("{text}: {:?} in {:.2?}", result.rows.len(), start.elapsed()),
            Err(error) => println!("{text}: {error} in {:.2?}", start.elapsed()),
        }
    }

    let start = Instant::now();
    for n in 0..200 {
        db.change(move |writer| writer.insert("letters", None, &letter(n)))?;
    }
    println!("a commit: {:.2?}", start.elapsed() / 200);
    let start = Instant::now();
    db.check()?;
    println!("check: no damage, in {:.2?}", start.elapsed());
    Ok(())
}

fn fill(path: &str, size: u64) -> Result<()> {
    let start = Instant::now();
    let db = Database::create(path)?;
    db.change(|writer| {
        let customer = Field::new("customer", Type::Int).indexed();
        let fields = vec![customer, Field::new("n", Type::Int), Field::new("text", Type::String)];
        writer.create_collection("letters", fields)
    })?;
    let mut first = 0;
    while fs::metadata(path).map_err(|error| Error::Store(StoreError::from(error)))?.len() < size {
        db.change(move |writer| {
            for n in first..first + BATCH {
                writer.insert("letters", None, &letter(n))?;
            }
            Ok(())
        })?;
        first += BATCH;
    }
    println!("{first} records in {:.0?}", start.elapsed());
    Ok(())
}

fn letter(n: u64) -> [Value<'static>; 3] {
    let customer = n.wrapping_mul(2_654_435_761) % CUSTOMERS;
    let text = format!("{:016x} ", n.wrapping_mul(0x9E37_79B9_7F4A_7C15)).repeat(110);
    [Value::Int(customer as i64), Value::Int(n as i64), Value::Str(text.into())]
}
