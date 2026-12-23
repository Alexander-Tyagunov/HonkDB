//! Measures common reads on the demo database.
//!
//! `cargo run --release -p lobster-core --example timings -- demo.lobster`
//!
//! With more arguments, it measures these queries: `-- shop.lobster "orders | take 5"`.

use std::hint::black_box;
use std::time::{Duration, Instant};

use lobster_core::{Database, QueryOptions, Result};

fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "demo.lobster".to_owned());
    let db = Database::open(path)?;

    let queries: Vec<String> = std::env::args().skip(2).collect();
    for text in &queries {
        let result = db.query(text, &QueryOptions::default())?;
        report(text, 50, || {
            black_box(db.query(text, &QueryOptions::default())?);
            Ok(())
        })?;
        println!("    {}, {} scanned", result.stats.plan, result.stats.scanned);
    }
    if !queries.is_empty() {
        return Ok(());
    }

    let snapshot = db.read()?;
    let orders = snapshot.count(snapshot.catalog().collection("orders")?)?;
    let mut id = 1;
    report("get order by id (API)", 100_000, || {
        id = (id * 7919 + 1) % orders + 1;
        let record = snapshot.get("orders", id)?;
        black_box(record.map(|r| r.value("total").map(drop)).transpose()?);
        Ok(())
    })?;

    for (name, runs, text) in [
        ("get order by id (query)", 20_000, "orders | where id = 4242"),
        ("filtered scan, 31k orders", 200, "orders | where note = 'gift wrap' | agg count()"),
        (
            "filtered scan, 63k items",
            200,
            "items | where quantity = 4 and price > 90 | agg count()",
        ),
        ("top 10 by index", 5_000, "orders | sort -total | take 10"),
        ("orders of one customer", 5_000, "orders | where customer = 77"),
        (
            "revenue by country over a link",
            50,
            "orders | group customer.country | agg count(), sum(total)",
        ),
    ] {
        let result = db.query(text, &QueryOptions::default())?;
        report(name, runs, || {
            black_box(db.query(text, &QueryOptions::default())?);
            Ok(())
        })?;
        println!("    {text}\n    {}, {} scanned", result.stats.plan, result.stats.scanned);
    }
    Ok(())
}

/// Prints the median and the 99th percentile.
fn report(name: &str, runs: usize, mut run: impl FnMut() -> Result<()>) -> Result<()> {
    let mut times: Vec<Duration> = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        run()?;
        times.push(start.elapsed());
    }
    times.sort_unstable();
    println!(
        "{name:<32} median {:>10.2?}   p99 {:>10.2?}",
        times[runs / 2],
        times[runs * 99 / 100]
    );
    Ok(())
}
