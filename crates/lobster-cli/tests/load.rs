//! The real server with many clients. It runs on request, because it needs minutes and a quiet
//! computer:
//!
//! ```bash
//! LOAD_SECONDS=600 cargo test --release -p lobster-cli --test load -- --ignored --nocapture
//! ```
//!
//! `LOAD_MEMORY=1024` gives the server the option `--memory 1024`.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

#[test]
#[ignore = "it needs minutes"]
fn the_server_holds_under_load() {
    let seconds = env::var("LOAD_SECONDS").map_or(20, |text| text.parse().unwrap());
    let time = Duration::from_secs(seconds);
    let dir = env::temp_dir().join(format!("lobster-load-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("shop.lobster");
    lobster(&["demo"], &db, &[]);
    let token = lobster(&["token", "add"], &db, &["load", "--role", "admin"]);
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
    let short = Duration::from_secs(5);
    let before = count(&mut client());
    report("read by id, 1 client", short, &run(1, short, client, by_id));
    let mut saved = run(100, short, client, insert);
    report("insert, 100 clients", short, &saved);
    report("sort of 62,941 rows, 20 clients", short, &run(20, short, client, heavy));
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
    let all = run(100, time, client, mixed);
    report("all of them, 100 clients", time, &all);
    println!("memory during this, in MiB: {:?}", samples.join().unwrap());
    println!("most memory: {} MiB", memory(server.id(), "VmHWM"));
    saved.extend(all.into_iter().filter(|(path, _)| *path == "/v1/write"));
    assert_eq!(count(&mut client()), before + saved.len(), "a saved record is not there");
    server.kill().unwrap();
    server.wait().unwrap();
    println!("{}", lobster(&["check"], &db, &[]).trim());
    fs::remove_dir_all(&dir).unwrap();
}

/// Many requests at the same time, each with the most values that one can have. `LOAD_MEMORY=256`
/// is the hardest case, and `LOAD_CLIENTS=1` shows what one request needs.
#[test]
#[ignore = "it needs much memory"]
fn requests_with_many_values_stay_in_the_memory() {
    let dir = env::temp_dir().join(format!("lobster-values-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("shop.lobster");
    lobster(&["demo"], &db, &[]);
    let tokens: Vec<_> = (0..4)
        .map(|n| lobster(&["token", "add"], &db, &[&format!("t{n}"), "--role", "write"]))
        .collect();
    let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
    let half = list(99_990);
    let clients = env::var("LOAD_CLIENTS").map_or(40, |text| text.parse().unwrap());
    let query = |params: &str| format!(r#"{{"query":"orders | take 1","params":{params}}}"#);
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
    let two = format!(r#"{{"a":{half},"b":{half}}}"#);
    let small = format!(r#"{{"a":{}}}"#, list(49_900));
    let long = query(&format!(r#"{{"a":{}}}"#, list(2_000_000)));
    for (name, path, body) in [
        ("more values than permitted, query", "/v1/query", long.clone()),
        ("more values than permitted, mcp", "/mcp", call("query", &long)),
        ("the most values, query", "/v1/query", query(&two)),
        ("the most values, mcp", "/mcp", call("query", &query(&small))),
        ("the most values, write", "/v1/write", changes(24_000)),
        ("the most values, write over mcp", "/mcp", call("write", &changes(6000))),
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
                        let status = Client::connect(address, token).status(path, body);
                        assert!([200, 400, 413, 503].contains(&status), "{status}");
                        status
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
    fs::remove_dir_all(&dir).unwrap();
}

fn lobster(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = common::lobster().args(command).arg(db).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

fn start(db: &Path) -> (Child, String) {
    let mut server = common::lobster()
        .arg("serve")
        .arg(db)
        .args(["--listen", "127.0.0.1:0"])
        .envs(env::var("LOAD_ARENAS").map(|count| ("MALLOC_ARENA_MAX", count)))
        .args(env::var("LOAD_MEMORY").iter().flat_map(|mib| ["--memory", mib]))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = BufReader::new(server.stderr.take().unwrap());
    let mut line = String::new();
    log.read_line(&mut line).unwrap();
    let address = line.split("http://").nth(1).unwrap().split('"').next().unwrap().to_owned();
    // Without a reader, the server loses lines of the log.
    thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
    (server, address)
}

/// In MiB. Only Linux knows the most memory until now, `VmHWM`. Others give the memory of now.
fn memory(id: u32, kind: &str) -> u64 {
    if let Ok(status) = fs::read_to_string(format!("/proc/{id}/status")) {
        let line = status.lines().find(|line| line.starts_with(kind)).unwrap();
        return line.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024;
    }
    let output = common::command(common::find("ps"))
        .args(["-o", "rss=", "-p", &id.to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().parse::<u64>().unwrap() / 1024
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
    rows.split(']').next().unwrap().parse().unwrap()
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

    fn status(&mut self, path: &str, body: &str) -> u16 {
        self.exchange(path, body).0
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
