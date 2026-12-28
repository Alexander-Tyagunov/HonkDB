//! Writes to the real server: a crash in the middle, and on request the memory and the time.
//!
//! ```bash
//! BULK_MEMORY=1024 cargo test --release -p honk-cli --test bulk -- --ignored --nocapture
//! ```

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use common::{Server, TestDir};

fn honk(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = common::honk().args(command).arg(db).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

/// A new database with one collection, and a token that can write.
fn new_db(name: &str) -> (TestDir, PathBuf, String) {
    let dir = common::directory(&format!("bulk-{name}"));
    let db = dir.join("shop.honk");
    honk(&["new"], &db, &[]);
    let token = honk(&["user", "add"], &db, &["load", "--role", "admin"]);
    (dir, db, token.trim().to_owned())
}

fn start(db: &Path, args: &[&str]) -> (Server, String) {
    let child = common::honk()
        .arg("serve")
        .arg(db)
        .args(["--listen", "127.0.0.1:0"])
        .args(args)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = Server(child);
    let mut log = BufReader::new(server.stderr.take().unwrap()).lines();
    let address = loop {
        let line = log.next().unwrap().unwrap();
        if let Some((_, rest)) = line.split_once("http://") {
            break rest.split('"').next().unwrap().to_owned();
        }
    };
    thread::spawn(move || log.for_each(drop));
    (server, address)
}

/// Returns the answer, or `None` when the server went away.
fn send(address: &str, token: &str, method: &str, path: &str, body: &str) -> Option<String> {
    send_with(address, token, &format!("{method} {path}"), "", body)
}

/// The same with more headers.
fn send_with(address: &str, token: &str, to: &str, more: &str, body: &str) -> Option<String> {
    let mut stream = TcpStream::connect(address).ok()?;
    let head = format!(
        "{to} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n{more}\
         Connection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body.as_bytes()));
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    (!answer.is_empty()).then_some(answer)
}

fn add_collection(address: &str, token: &str) {
    let fields = r#"[{"name":"name","type":"string"},{"name":"number","type":"int"}]"#;
    let create = format!(r#"{{"op":"create_collection","collection":"items","fields":{fields}}}"#);
    let index = r#"{"op":"create_index","collection":"items","field":"number"}"#;
    let body = format!(r#"{{"changes":[{{"op":"keep_history","days":30}},{create},{index}]}}"#);
    let answer = send(address, token, "POST", "/v1/write", &body).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

fn line(i: usize) -> String {
    let record = format!(r#"{{"name":"item {i}","number":{}}}"#, i * 7919 % 1_000_003);
    format!("{{\"op\":\"insert\",\"collection\":\"items\",\"record\":{record}}}\n")
}

fn count(db: &Path) -> usize {
    let text = honk(&["query"], db, &["items | agg count()"]);
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap();
    let value = &answer["rows"][0][0];
    value.as_u64().unwrap_or_else(|| value.as_str().unwrap().parse().unwrap()) as usize
}

/// A crash at different times of a load leaves all of its records or none.
#[test]
fn a_crash_leaves_all_of_a_load_or_nothing() {
    const LINES: usize = 20_000;
    let (_dir, db, token) = new_db("crash");
    let (mut server, mut address) = start(&db, &[]);
    add_collection(&address, &token);
    let body = "{}\n".to_owned() + &(0..LINES).map(line).collect::<String>();
    let begin = Instant::now();
    let answer = send(&address, &token, "POST", "/v1/load", &body).unwrap();
    let time = begin.elapsed();
    assert!(answer.contains("\"inserted\":20000"), "{answer}");
    let mut saved = LINES;
    for step in 1..=8 {
        let answer = thread::scope(|scope| {
            let client = scope.spawn(|| send(&address, &token, "POST", "/v1/load", &body));
            thread::sleep(time * step / 8);
            server.kill().unwrap();
            server.wait().unwrap();
            client.join().unwrap()
        });
        honk(&["check"], &db, &[]);
        let now = count(&db);
        let is_saved = answer.is_some_and(|answer| answer.contains("\"committed\":true"));
        // Without an answer, the client does not know which one of the two it is.
        assert!(now == saved + LINES || (now == saved && !is_saved), "{saved} {now} {is_saved}");
        saved = now;
        (server, address) = start(&db, &[]);
    }
    server.kill().unwrap();
    server.wait().unwrap();
}

/// The server stops at different times of a write, also between the commit and the answer. The client
/// sends the write again with the same key, and it must be there one time.
#[test]
fn a_write_with_a_key_survives_a_crash_one_time() {
    /// So many records make the write long enough to stop it in the middle.
    const LINES: usize = 500;
    /// So many rounds spread their kills over the whole write.
    const SPREAD: usize = 24;
    /// The most rounds until there are enough kills in the middle.
    const MOST: usize = 120;
    let (_dir, db, token) = new_db("key");
    let (mut server, mut address) = start(&db, &[]);
    add_collection(&address, &token);
    server.kill().unwrap();
    server.wait().unwrap();
    let mut time = Duration::ZERO;
    // The kills before the first page of the write, those in the middle, and those after the answer.
    let mut seen = [0; 3];
    // After the spread, the time of a kill and its last step, in seconds, for each of the two paths.
    let mut aims = [(0.0_f64, 0.0_f64); 2];
    for round in 0..MOST {
        if round == SPREAD {
            aims = [(time.as_secs_f64(), time.as_secs_f64() / 4.0); 2];
        }
        if round >= SPREAD && seen[1] >= 3 {
            break;
        }
        let key = format!("Idempotency-Key: a-key-only-for-this-test-{round}\r\n");
        let lines: Vec<_> = (0..LINES).map(|i| line(round * LINES + i)).collect();
        let (to, body) = if round % 2 == 0 {
            ("POST /v1/write", format!(r#"{{"changes":[{}]}}"#, lines.join(",")))
        } else {
            ("POST /v1/load", format!("{{}}\n{}", lines.concat()))
        };
        // Windows lets nobody read the file while a server has it.
        let before = fs::read(&db).unwrap();
        (server, address) = start(&db, &[]);
        let first = thread::scope(|scope| {
            let begin = Instant::now();
            let client = scope.spawn(|| send_with(&address, &token, to, &key, &body));
            // The first two rounds wait for the answer, so their writes are there in any case.
            let answer = if round < 2 {
                let answer = client.join().unwrap();
                time = begin.elapsed();
                answer
            } else {
                thread::sleep(if round < SPREAD {
                    time * round as u32 / 20
                } else {
                    Duration::from_secs_f64(aims[round % 2].0)
                });
                server.kill().unwrap();
                client.join().unwrap()
            };
            let _ = server.kill();
            server.wait().unwrap();
            answer
        });
        let is_answered = first.is_some_and(|answer| answer.contains("\"committed\":true"));
        let has_begun = fs::read(&db).unwrap() != before;
        (server, address) = start(&db, &[]);
        let answer = send_with(&address, &token, to, &key, &body).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "round {round}: {answer}");
        let is_replay = answer.to_lowercase().contains("honk-replayed: yes");
        assert!(is_replay || !is_answered, "round {round}: {answer}");
        let place = if is_answered { 2 } else { usize::from(has_begun) };
        seen[place] += 1;
        // One measured time is wrong on a busy computer. So a kill that was too early makes the next one
        // later, and the other way round. The step grows in one direction and halves at each turn.
        if round >= SPREAD && place != 1 {
            let (wait, step) = &mut aims[round % 2];
            let is_same = (*step > 0.0) == (place == 0);
            *step *= if is_same { 1.5 } else { -0.5 };
            *wait = (*wait + *step).max(0.0);
        }
        server.kill().unwrap();
        server.wait().unwrap();
        honk(&["check"], &db, &[]);
        assert_eq!(count(&db), (round + 1) * LINES, "round {round}, a replay: {is_replay}");
    }
    println!("kills before, in and after the write: {seen:?}");
    assert!(seen[1] >= 3, "too few kills in the middle of a write: {seen:?}");
}

/// The memory that the server uses now, in MiB.
fn memory(id: u32) -> u64 {
    common::memory(id, "VmRSS") as u64 / 1024
}

/// One change can use many collections, and each one has 20 patterns.
#[test]
#[cfg_attr(windows, ignore = "it asks `ps` for the memory of the server")]
fn the_patterns_of_many_collections_stay_in_the_memory() {
    const COLLECTIONS: usize = 12;
    let (dir, db, token) = new_db("patterns");
    let (mut server, address) = start(&db, &["--memory", "256"]);
    let write = |changes: Vec<serde_json::Value>| {
        let body = serde_json::json!({ "changes": changes }).to_string();
        let answer = send(&address, &token, "POST", "/v1/write", &body).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    };
    // Each pattern is slow and keeps much memory.
    let one = |i: usize| format!(r"not text matches '(.*[a-m].{{12,{}}}){{3}}\d'", 40 + i);
    let checks: Vec<_> = (0..20).map(|i| serde_json::json!({ "condition": one(i) })).collect();
    let fields = serde_json::json!([{ "name": "text", "type": "string" }]);
    for i in 0..COLLECTIONS {
        let name = format!("c{i}");
        write(vec![
            serde_json::json!({ "op": "create_collection", "collection": name, "fields": fields }),
            serde_json::json!({ "op": "set_checks", "collection": name, "checks": checks }),
        ]);
    }
    let mut random = 1_u32;
    let mut letter = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        char::from(b'a' + (random >> 24) as u8 % 26)
    };
    let text: String = (0..1000).map(|_| letter()).collect();
    let insert = |i: usize| {
        let record = serde_json::json!({ "text": text });
        serde_json::json!({ "op": "insert", "collection": format!("c{i}"), "record": record })
    };
    let before = memory(server.id());
    let is_done = AtomicBool::new(false);
    let peak = thread::scope(|scope| {
        let peak = scope.spawn(|| {
            let mut peak = 0;
            while !is_done.load(Ordering::Relaxed) {
                peak = peak.max(memory(server.id()));
                thread::sleep(Duration::from_millis(20));
            }
            peak
        });
        write((0..COLLECTIONS).map(insert).collect());
        is_done.store(true, Ordering::Relaxed);
        peak.join().unwrap()
    });
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(peak < before + 70, "{before} to {peak} MiB");
    fs::remove_dir_all(dir).unwrap();
}

/// Shows the memory after each 100 queries that the server refuses. Their JSON has 49,900 values, and
/// `BULK_REFUSED` is their number.
#[test]
#[ignore = "it is a measurement"]
fn refused_queries_do_not_fill_the_memory() {
    let number = env::var("BULK_REFUSED").map_or(1000, |text| text.parse::<usize>().unwrap());
    let (_dir, db, token) = new_db("refused");
    let (mut server, address) = start(&db, &["--memory", "256"]);
    add_collection(&address, &token);
    let values = "1,".repeat(49_900 - 1) + "1";
    let twice = format!(r#"{{"query":"items","params":{{"a":[{values}]}},"query":"items"}}"#);
    let unknown = format!(r#"{{"query":"items","params":{{"a":[{values}]}},"more":1}}"#);
    let wrong = format!(r#"{{"query":"none","params":{{"a":[{values}]}}}}"#);
    for (name, body) in [("a repeated name", twice), ("a member", unknown), ("a query", wrong)] {
        let mut all = vec![memory(server.id())];
        for i in 1..=number {
            let answer = send(&address, &token, "POST", "/v1/query", &body).unwrap();
            assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
            if i % 100 == 0 {
                all.push(memory(server.id()));
            }
        }
        println!("{name}: {all:?} MiB");
    }
    server.kill().unwrap();
    server.wait().unwrap();
}

/// Shows the most memory while the server tries an index of many records, and the time that the
/// command of the owner needs to make it. `BULK_LOADS` is the number of loads of 100,000 records.
#[test]
#[ignore = "it is a measurement"]
fn an_index_of_many_records_stays_in_its_memory() {
    const LINES: usize = 100_000;
    let loads = env::var("BULK_LOADS").map_or(30, |text| text.parse::<usize>().unwrap());
    let (dir, db, token) = new_db("index");
    let (mut server, address) = start(&db, &["--memory", "1024"]);
    add_collection(&address, &token);
    for load in 0..loads {
        let lines: String = (0..LINES).map(|i| line(load * LINES + i)).collect();
        let answer = send(&address, &token, "POST", "/v1/load", &format!("{{}}\n{lines}")).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }
    server.kill().unwrap();
    server.wait().unwrap();

    /// Returns the result and the most memory of a program in MiB until it ends.
    fn watch<T: Send>(id: u32, run: impl FnOnce() -> T + Send) -> (T, u64) {
        let is_done = AtomicBool::new(false);
        thread::scope(|scope| {
            let peak = scope.spawn(|| {
                let mut peak = 0;
                while !is_done.load(Ordering::Relaxed) {
                    peak = peak.max(memory(id));
                    thread::sleep(Duration::from_millis(5));
                }
                peak
            });
            let result = run();
            is_done.store(true, Ordering::Relaxed);
            (result, peak.join().unwrap())
        })
    }

    // A new process, so the memory of the loads does not count.
    let (mut server, address) = start(&db, &["--memory", "256"]);
    let before = memory(server.id());
    let index = r#"{"op":"create_index","collection":"items","field":"name"}"#;
    for is_dry in [true, false] {
        let body = format!(r#"{{"changes":[{index}],"dry_run":{is_dry}}}"#);
        let begin = Instant::now();
        let (answer, peak) =
            watch(server.id(), || send(&address, &token, "POST", "/v1/write", &body).unwrap());
        let status = answer.lines().next().unwrap();
        println!("dry run {is_dry}: {status}, {before} to {peak} MiB, {:.1?}", begin.elapsed());
        // The limit for the work of a request, and room for the cache.
        assert!(peak < before + 256, "{before} to {peak} MiB");
    }
    server.kill().unwrap();
    server.wait().unwrap();

    let file = dir.join("changes.json");
    fs::write(&file, format!(r#"{{"changes":[{index}]}}"#)).unwrap();
    let begin = Instant::now();
    honk(&["schema", "apply"], &db, &["--file", file.to_str().unwrap()]);
    println!("the command: {:.1?}", begin.elapsed());
    honk(&["check"], &db, &[]);
}

/// Shows the memory and the time of the largest load. `BULK_TOKENS` tokens send one each. While it
/// runs, another client measures the longest wait of a small write.
#[test]
#[ignore = "it needs much memory"]
fn the_largest_load_stays_in_its_memory() {
    let number = |name: &str, usual: usize| {
        env::var(name).map_or(usual, |text| text.parse::<usize>().unwrap())
    };
    let (_dir, db, token) = new_db("memory");
    let tokens: Vec<_> = (0..number("BULK_TOKENS", 1))
        .map(|n| honk(&["user", "add"], &db, &[&format!("t{n}"), "--role", "write"]))
        .collect();
    let limit = number("BULK_MEMORY", 256).to_string();
    let (mut server, address) = start(&db, &["--memory", &limit]);
    add_collection(&address, &token);
    let info = send(&address, &token, "GET", "/v1/info", "").unwrap();
    let most = info.split("\"load_bytes\":").nth(1).unwrap().split(',').next().unwrap();
    let most: usize = most.parse().unwrap();
    let mut body = "{}\n".to_owned();
    for i in 0.. {
        let line = line(i);
        if body.len() + line.len() > most {
            break;
        }
        body.push_str(&line);
    }
    let (id, before) = (server.id(), memory(server.id()));
    let is_done = AtomicBool::new(false);
    let small = format!(r#"{{"changes":[{}]}}"#, line(1).trim());
    thread::scope(|scope| {
        let peak = scope.spawn(|| {
            let mut peak = 0;
            while !is_done.load(Ordering::Relaxed) {
                peak = peak.max(memory(id));
                thread::sleep(Duration::from_millis(20));
            }
            peak
        });
        let wait = scope.spawn(|| {
            let mut longest = Duration::ZERO;
            while !is_done.load(Ordering::Relaxed) {
                let start = Instant::now();
                send(&address, &token, "POST", "/v1/write", &small).unwrap();
                longest = longest.max(start.elapsed());
            }
            longest
        });
        let start = Instant::now();
        let loads: Vec<_> = tokens
            .iter()
            .map(|token| scope.spawn(|| send(&address, token.trim(), "POST", "/v1/load", &body)))
            .collect();
        for load in loads {
            let answer = load.join().unwrap().unwrap();
            println!("{}", answer.lines().next().unwrap());
        }
        let time = start.elapsed();
        is_done.store(true, Ordering::Relaxed);
        let (peak, wait) = (peak.join().unwrap(), wait.join().unwrap());
        println!(
            "--memory {limit}: {} loads of {} MiB in {time:.1?}, memory {before} to {peak} MiB, a \
             small write waited {wait:.1?}",
            tokens.len(),
            body.len() >> 20
        );
    });
    server.kill().unwrap();
    server.wait().unwrap();
}
