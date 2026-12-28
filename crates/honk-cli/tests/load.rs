//! The real server with many clients. It runs on request, because it needs minutes and a quiet
//! computer:
//!
//! ```bash
//! LOAD_SECONDS=600 cargo test --release -p honk-cli --test load -- --ignored --nocapture
//! ```
//!
//! `LOAD_MEMORY=1024` gives the server the option `--memory 1024`.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use std::{env, thread};

use common::{Server, TestDir};

#[test]
#[ignore = "it needs minutes"]
fn the_server_holds_under_load() {
    let seconds = env::var("LOAD_SECONDS").map_or(20, |text| text.parse().unwrap());
    load("load", Duration::from_secs(5), Duration::from_secs(seconds), 100, 20);
}

/// The large tests of this file run by hand only. These two small runs of the same code are in each run
/// of all tests, so that a change of the server cannot break the large ones without a word.
#[test]
#[cfg_attr(windows, ignore = "it asks `ps` for the memory of the server")]
fn the_test_of_the_load_still_works() {
    load("small-load", Duration::from_millis(100), Duration::from_millis(300), 4, 1);
}

#[test]
#[cfg_attr(windows, ignore = "it asks `ps` for the memory of the server")]
fn the_test_of_many_values_still_works() {
    many_values("few-values", 1);
}

fn load(name: &str, short: Duration, time: Duration, clients: u64, heavy_clients: u64) {
    let dir = TestDir::new(name);
    let db = dir.join("shop.honk");
    honk(&["demo"], &db, &[]);
    let token = honk(&["user", "add"], &db, &["load", "--role", "admin"]);
    let (mut server, address) = start(&db);
    let client = || Client::connect(&address, token.trim());

    let by_id =
        |i: u64| ("/v1/query", format!(r#"{{"query":"orders | where id = {}"}}"#, i % 31_000 + 1));
    let insert = |i: u64| {
        let record = format!(r#"{{"name":"load {i}","category":"load","price":"1.50"}}"#);
        let change = format!(r#"{{"op":"insert","collection":"products","record":{record}}}"#);
        ("/v1/write", format!(r#"{{"changes":[{change}]}}"#))
    };
    let heavy = |_: u64| {
        ("/v1/query", r#"{"query":"items | sort -price, id","max_rows":100000}"#.to_owned())
    };
    let before = count(&mut client());
    report("read by id, 1 client", short, &run(1, short, client, by_id));
    let mut saved = run(clients, short, client, insert);
    report(&format!("insert, {clients} clients"), short, &saved);
    let sorts = run(heavy_clients, short, client, heavy);
    report(&format!("sort of 62,941 rows, {heavy_clients} clients"), short, &sorts);
    println!("most memory until now: {} MiB", memory(server.id(), "VmHWM"));

    let mixed = |i: u64| match i % 200 {
        0 => heavy(i),
        n if n % 4 == 1 => insert(i),
        _ => by_id(i),
    };
    let id = server.id();
    // Memory that grows from sample to sample would be a leak.
    let samples = thread::spawn(move || {
        let sample = |_| {
            thread::sleep(time / 11);
            memory(id, "VmRSS")
        };
        (0..10).map(sample).collect::<Vec<_>>()
    });
    let all = run(clients, time, client, mixed);
    report(&format!("all of them, {clients} clients"), time, &all);
    println!("memory during this, in MiB: {:?}", samples.join().unwrap());
    println!("most memory: {} MiB", memory(server.id(), "VmHWM"));
    saved.extend(all.into_iter().filter(|(path, _)| *path == "/v1/write"));
    assert_eq!(count(&mut client()), before + saved.len(), "a saved record is not there");
    server.kill().unwrap();
    server.wait().unwrap();
    println!("{}", honk(&["check"], &db, &[]).trim());
}

/// Many requests at the same time, each with the most values that one can have. `LOAD_MEMORY=256`
/// is the hardest case, and `LOAD_CLIENTS=1` shows what one request needs.
#[test]
#[ignore = "it needs much memory"]
fn requests_with_many_values_stay_in_the_memory() {
    many_values("values", env::var("LOAD_CLIENTS").map_or(40, |text| text.parse().unwrap()));
}

fn many_values(name: &str, clients: usize) {
    let dir = TestDir::new(name);
    let db = dir.join("shop.honk");
    honk(&["demo"], &db, &[]);
    let tokens: Vec<_> = (0..4)
        .map(|n| honk(&["user", "add"], &db, &[&format!("t{n}"), "--role", "write"]))
        .collect();
    let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
    let query = |a: usize, b: usize| {
        let (a, b) = (list(a), list(b));
        let text = "orders | where id in $a or id in $b | take 1";
        format!(r#"{{"query":"{text}","params":{{"a":{a},"b":{b}}}}}"#)
    };
    let call = |tool: &str, args: &str| {
        let params = format!(r#"{{"name":"{tool}","arguments":{args}}}"#);
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{params}}}"#)
    };
    let record = format!(r#"{{"name":"{}","category":"x","price":"1"}}"#, "y".repeat(40));
    let change = format!(r#"{{"op":"insert","collection":"products","record":{record}}}"#);
    let changes = |n: usize| {
        let all = vec![change.as_str(); n].join(",");
        format!(r#"{{"dry_run":true,"changes":[{all}]}}"#)
    };
    // The server reads all values of a request before it knows that a query cannot have so many. The last
    // part must be in the answer, or the request does not show the memory that it needs.
    let large = "request_too_large";
    let too_many = "more than 10000 values";
    for (name, path, body, status, part) in [
        ("more values than permitted, query", "/v1/query", query(2_000_000, 1), 413, large),
        (
            "more values than permitted, mcp",
            "/mcp",
            call("query", &query(2_000_000, 1)),
            413,
            large,
        ),
        ("the most values that are read, query", "/v1/query", query(99_990, 99_990), 400, too_many),
        (
            "the most values that are read, mcp",
            "/mcp",
            call("query", &query(49_900, 1)),
            200,
            too_many,
        ),
        ("the most values, query", "/v1/query", query(5000, 5000), 200, "rows"),
        ("the most values, mcp", "/mcp", call("query", &query(5000, 5000)), 200, "rows"),
        ("the most values, write", "/v1/write", changes(24_000), 200, "records"),
        ("the most values, write over mcp", "/mcp", call("write", &changes(6000)), 200, "records"),
    ] {
        // Memory that an earlier part used must not hide what this one needs.
        let (mut server, address) = start(&db);
        let id = server.id();
        let first = memory(id, "VmRSS");
        let mut most = 0;
        thread::scope(|scope| {
            let all: Vec<_> = (0..clients)
                .map(|n| {
                    let (address, token, body) = (&address, tokens[n % 4].trim(), &body);
                    scope.spawn(move || {
                        let (found, answer) = Client::connect(address, token).exchange(path, body);
                        // One client finds a place each time.
                        let is_busy = clients > 1 && found == 503;
                        // A server with little memory takes only shorter requests.
                        let is_small = env::var_os("LOAD_MEMORY").is_some() && found == 413;
                        let is_good = found == status && answer.contains(part);
                        let start = answer.get(..300).unwrap_or(&answer);
                        assert!(is_good || is_busy || is_small, "{name}: {found} {start}");
                        found
                    })
                })
                .collect();
            while all.iter().any(|thread| !thread.is_finished()) {
                most = most.max(memory(id, "VmRSS"));
                thread::sleep(Duration::from_millis(5));
            }
            let mut answers = [200, 400, 413, 503].map(|status| (status, 0));
            for status in all.into_iter().map(|thread| thread.join().unwrap()) {
                answers.iter_mut().find(|(one, _)| *one == status).unwrap().1 += 1;
            }
            most = most.max(memory(id, "VmHWM"));
            println!("{name}, {} KiB: {first} to {most} MiB, {answers:?}", body.len() / 1024);
        });
        server.kill().unwrap();
        server.wait().unwrap();
    }
}

fn honk(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = common::honk().args(command).arg(db).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

fn start(db: &Path) -> (Server, String) {
    let child = common::honk()
        .arg("serve")
        .arg(db)
        .args(["--listen", "127.0.0.1:0", "--rate", "0"])
        .envs(env::var("LOAD_ARENAS").map(|count| ("MALLOC_ARENA_MAX", count)))
        .args(env::var("LOAD_MEMORY").iter().flat_map(|mib| ["--memory", mib]))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = Server(child);
    let mut log = BufReader::new(server.stderr.take().unwrap());
    // A warning can come before the line with the address, for example when the user is root.
    let line = log.by_ref().lines().map(|line| line.unwrap()).find(|line| line.contains("http://"));
    let line = line.expect("the server starts");
    let address = line.split("http://").nth(1).unwrap().split('"').next().unwrap().to_owned();
    // Without a reader, the server loses lines of the log.
    thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
    (server, address)
}

/// In MiB.
fn memory(id: u32, kind: &str) -> u64 {
    common::memory(id, kind) as u64 / 1024
}

/// The path and the time of each request.
type Times = Vec<(&'static str, Duration)>;

fn run(
    clients: u64,
    time: Duration,
    connect: impl Fn() -> Client + Sync,
    request: impl Fn(u64) -> (&'static str, String) + Sync,
) -> Times {
    let end = Instant::now() + time;
    let one = |first: u64| {
        let (mut client, mut times) = (connect(), Times::new());
        for i in (0_u64..).map(|n| first * 7919 + n) {
            if Instant::now() >= end {
                break;
            }
            let (path, body) = request(i);
            let start = Instant::now();
            client.send(path, &body);
            times.push((path, start.elapsed()));
        }
        times
    };
    thread::scope(|scope| {
        let threads: Vec<_> = (0..clients).map(|n| scope.spawn(move || one(n))).collect();
        threads.into_iter().flat_map(|thread| thread.join().unwrap()).collect()
    })
}

fn report(name: &str, time: Duration, times: &Times) {
    let mut sorted: Vec<_> = times.iter().map(|(_, time)| time.as_secs_f64() * 1000.0).collect();
    sorted.sort_by(f64::total_cmp);
    let part = |n: usize| sorted[(sorted.len() * n / 100).min(sorted.len() - 1)];
    let rate = sorted.len() as f64 / time.as_secs_f64();
    println!(
        "{name}: {rate:.0} for each second, 50% {:.2} ms, 99% {:.2} ms, longest {:.2} ms",
        part(50),
        part(99),
        part(100)
    );
}

fn count(client: &mut Client) -> usize {
    let body = client.send("/v1/query", r#"{"query":"products | agg n = count()"}"#);
    let rows = body.split("\"rows\":[[").nth(1).unwrap();
    rows.split(']').next().unwrap().trim_matches('"').parse().unwrap()
}

struct Client {
    stream: BufReader<TcpStream>,
    head: String,
}

impl Client {
    fn connect(address: &str, token: &str) -> Self {
        let stream = TcpStream::connect(address).unwrap();
        stream.set_nodelay(true).unwrap();
        let head = format!("HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n");
        Self { stream: BufReader::new(stream), head }
    }

    /// Stops the test when the answer is not "200 OK".
    fn send(&mut self, path: &str, body: &str) -> String {
        let (status, answer) = self.exchange(path, body);
        assert_eq!(status, 200, "{answer}");
        answer
    }

    fn exchange(&mut self, path: &str, body: &str) -> (u16, String) {
        let (head, size) = (&self.head, body.len());
        let types = "Content-Type: application/json\r\nAccept: application/json, text/event-stream";
        let text = format!("POST {path} {head}{types}\r\nContent-Length: {size}\r\n\r\n{body}");
        self.stream.get_mut().write_all(text.as_bytes()).unwrap();
        let (mut status, mut size) = (String::new(), 0);
        self.stream.read_line(&mut status).unwrap();
        loop {
            let mut line = String::new();
            self.stream.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                size = value.trim().parse().unwrap();
            }
        }
        let mut answer = vec![0; size];
        self.stream.read_exact(&mut answer).unwrap();
        let status = status.split(' ').nth(1).unwrap().parse().unwrap();
        (status, String::from_utf8(answer).unwrap())
    }
}
