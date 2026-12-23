//! Compares commits and reads of a plain file and of an encrypted one.
//!
//! `cargo run --release -p lobster-core --example commits -- <an empty folder>`
//!
//! The two files take turns, so that other work on the computer changes both in the same way.

use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lobster_core::{Database, Field, QueryOptions, Result, Secret, Type, Value};

const RECORDS: i64 = 100_000;
const COMMITS: usize = 1_000;

fn main() -> Result<()> {
    let folder = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".to_owned()));
    let secret = Secret::Key([7; 32].into());
    let plain = filled(folder.join("plain.lobster"), None)?;
    let locked = filled(folder.join("locked.lobster"), Some(&secret))?;
    let options = QueryOptions::default();

    for size in [1, 100] {
        compare(&format!("commit of {size} records"), COMMITS, &plain, &locked, |db| {
            db.change(move |writer| {
                for n in 0..size {
                    writer.insert(
                        "orders",
                        None,
                        &[Value::Int(n), Value::Str("a new order".into())],
                    )?;
                }
                Ok(())
            })
        })?;
    }
    compare("scan of all records, in memory", 100, &plain, &locked, |db| {
        black_box(db.query("orders | where note = 'none' | agg count()", &options)?);
        Ok(())
    })
}

fn filled(path: PathBuf, secret: Option<&Secret>) -> Result<Database> {
    let db = Database::create_as(path, secret)?;
    db.change(|writer| {
        writer.create_collection(
            "orders",
            vec![Field::new("total", Type::Int), Field::new("note", Type::String)],
        )?;
        for n in 0..RECORDS {
            writer.insert(
                "orders",
                None,
                &[Value::Int(n), Value::Str("an order of the shop".into())],
            )?;
        }
        Ok(())
    })?;
    Ok(db)
}

fn compare(
    name: &str,
    runs: usize,
    plain: &Database,
    locked: &Database,
    mut work: impl FnMut(&Database) -> Result<()>,
) -> Result<()> {
    let mut times = [Vec::new(), Vec::new()];
    for run in 0..runs * 2 {
        // The order changes, so that no file is always the first one.
        let which = (run + run / 2) % 2;
        let start = Instant::now();
        work(if which == 0 { plain } else { locked })?;
        times[which].push(start.elapsed());
    }
    let [plain, locked] = times.map(|mut all| {
        all.sort_unstable();
        (all[all.len() / 2], all[all.len() * 95 / 100])
    });
    let ms = |t: Duration| t.as_secs_f64() * 1e3;
    println!(
        "{name}: median {:.3} ms plain, {:.3} ms encrypted ({:+.1} %); 95th percentile {:.3} and {:.3} ms",
        ms(plain.0),
        ms(locked.0),
        (ms(locked.0) / ms(plain.0) - 1.0) * 100.0,
        ms(plain.1),
        ms(locked.1),
    );
    Ok(())
}
