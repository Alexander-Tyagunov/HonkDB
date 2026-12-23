//! The limits P1 to P3 of `docs/release-ready.md`, with the demo shop. The computer must be quiet:
//!
//! ```bash
//! cargo test --release -p lobster-import --test speed -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::hint::black_box;
use std::time::{Duration, Instant};
use std::{env, fs, process};

use lobster_core::{Database, QueryOptions};
use lobster_import::demo;

#[test]
#[ignore = "it needs a release build and a quiet computer"]
fn reads_stay_below_their_limits() {
    let path = env::temp_dir().join(format!("lobster-speed-{}.lobster", process::id()));
    let db = Database::create(&path).unwrap();
    demo::fill(&db).unwrap();
    let query = |text: &'static str| {
        let db = &db;
        move || drop(black_box(db.query(text, &QueryOptions::default()).unwrap()))
    };

    let snapshot = db.read().unwrap();
    let mut id = 1;
    // One read is shorter than the steps of the clock, so this measures 1000 at a time.
    let by_id = median(200, || {
        for _ in 0..1000 {
            id = (id * 7919 + 1) % 31_000 + 1;
            black_box(snapshot.get("orders", id).unwrap());
        }
    });
    let times = [
        ("P1, 1000 reads by id", by_id, Duration::from_millis(1)),
        (
            "P2, query by id",
            median(20_000, query("orders | where id = 4242")),
            Duration::from_micros(10),
        ),
        (
            "P3, scan and sum",
            median(200, query("orders | agg count(), sum(total)")),
            Duration::from_millis(5),
        ),
    ];
    fs::remove_file(&path).unwrap();
    for (name, time, limit) in times {
        println!("{name}: {time:.2?}, the limit is {limit:?}");
        assert!(time < limit, "{name}");
    }
}

fn median(runs: usize, mut run: impl FnMut()) -> Duration {
    let mut times: Vec<_> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[runs / 2]
}
