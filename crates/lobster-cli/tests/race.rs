//! Clients that change the same record at the same time, through `lobster serve`.
//!
//! No test waits for a fixed time. A barrier releases the requests together, and each other order comes
//! from an answer that a client has read.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Barrier;
use std::thread;

use common::TestDir;
use lobster_core::{Database, QueryOptions};
use serde_json::{Value as Json, json};

const ROUNDS: usize = 40;
const CLIENTS: usize = 4;
const ADDITIONS: usize = 20;
/// A comparison fails only when another addition was saved after the read. So a client needs no more
/// tries than there are additions.
const TRIES: usize = CLIENTS * ADDITIONS;

#[derive(Debug, PartialEq)]
struct Answer {
    status: u16,
    is_replay: bool,
    body: Json,
}

impl Answer {
    fn is_saved(&self) -> bool {
        self.status == 200
    }

    /// Returns `true` for `record_changed`, and stops the test when the error tells more than the
    /// contract permits.
    fn is_changed(&self) -> bool {
        let error = &self.body["error"];
        let is_changed = self.status == 409 && error["code"] == "record_changed";
        if is_changed {
            assert_eq!(error["position"], 1, "{error}");
            assert!(error.get("detail").is_none(), "{error}");
        }
        is_changed
    }
}

/// A server with one record: `n` is 0, and `note` is empty.
struct Shop {
    program: common::Server,
    address: String,
    token: String,
    db: PathBuf,
    _dir: TestDir,
}

impl Shop {
    fn start(name: &str) -> Self {
        let dir = common::directory(&format!("race-{name}"));
        let db = dir.join("shop.lobster");
        let run = |command: &[&str], args: &[&str]| {
            let output = common::lobster().args(command).arg(&db).args(args).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        run(&["new"], &[]);
        let token = run(&["token", "add"], &["test", "--role", "write"]);
        let child = common::lobster()
            .arg("serve")
            .arg(&db)
            .args(["--listen", "127.0.0.1:0"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut program = common::Server(child);
        let mut log = BufReader::new(program.stderr.take().unwrap()).lines();
        let address = loop {
            let line = log.next().unwrap().unwrap();
            if let Some((_, rest)) = line.split_once("http://") {
                break rest.split('"').next().unwrap().to_owned();
            }
        };
        // Without a reader, the server loses lines of the log.
        thread::spawn(move || log.for_each(drop));
        let shop = Self { program, address, token, db, _dir: dir };
        let fields = json!([{ "name": "n", "type": "int" }, { "name": "note", "type": "string" }]);
        let changes = json!({ "changes": [
            { "op": "create_collection", "collection": "counters", "fields": fields },
            { "op": "insert", "collection": "counters", "record": { "n": "0" } },
        ] });
        let made = shop.post("/v1/write", None, &changes);
        assert!(made.is_saved(), "{made:?}");
        shop
    }

    fn connect(&self) -> TcpStream {
        TcpStream::connect(&self.address).unwrap()
    }

    fn send(&self, stream: &mut TcpStream, path: &str, key: Option<&str>, body: &Json) {
        let body = body.to_string();
        let key = key.map_or(String::new(), |key| format!("Idempotency-Key: {key}\r\n"));
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
             Authorization: Bearer {}\r\n{key}Content-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
    }

    fn post(&self, path: &str, key: Option<&str>, body: &Json) -> Answer {
        let mut stream = self.connect();
        self.send(&mut stream, path, key, body);
        read(stream)
    }

    fn write(&self, body: &Json) -> Answer {
        self.post("/v1/write", None, body)
    }

    /// Sends one write for each body. All connections are open before the first request goes out.
    fn write_together(&self, key: Option<&str>, bodies: [&Json; 2]) -> [Answer; 2] {
        let barrier = Barrier::new(bodies.len());
        // A thread that fails before the barrier would leave the other one there for ever.
        let requests = bodies.map(|body| (self.connect(), body));
        let one = |(mut stream, body): (TcpStream, &Json)| {
            barrier.wait();
            self.send(&mut stream, "/v1/write", key, body);
            read(stream)
        };
        thread::scope(|scope| {
            let one = &one;
            let threads = requests.map(|request| scope.spawn(move || one(request)));
            threads.map(|thread| thread.join().unwrap())
        })
    }

    /// The values of `n` and `note`.
    fn record(&self) -> (i64, Json) {
        let query = json!({ "query": "counters | where id = 1 | select n, note" });
        let answer = self.post("/v1/query", None, &query);
        assert!(answer.is_saved(), "{answer:?}");
        let row = &answer.body["rows"][0];
        (row[0].as_str().unwrap().parse().unwrap(), row[1].clone())
    }

    fn n(&self) -> i64 {
        self.record().0
    }

    /// Stops the server as a container does, and reads the file.
    ///
    /// The server is the only program that can write to the file. After its process has ended, no
    /// request can change the value any more, also one whose client went away.
    fn stop_and_read(mut self) -> i64 {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, kill_process};
            kill_process(Pid::from_child(&self.program), Signal::TERM).unwrap();
        }
        #[cfg(not(unix))]
        self.program.kill().unwrap();
        self.program.wait().unwrap();
        let db = Database::open(&self.db).unwrap();
        assert!(db.check().is_ok());
        let result = db.query("counters | where id = 1 | select n", &QueryOptions::default());
        result.unwrap().rows[0][0].to_string().parse().unwrap()
    }
}

fn read(mut stream: TcpStream) -> Answer {
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    Answer {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        is_replay: head.to_ascii_lowercase().contains("\r\nlobster-replayed: yes"),
        body: serde_json::from_str(body).unwrap(),
    }
}

/// An update of the record, with the old value of `n` when the client compares.
fn update(expected: Option<i64>, record: &Json) -> Json {
    let mut change =
        json!({ "op": "update", "collection": "counters", "id": "1", "record": record });
    if let Some(n) = expected {
        change["expected"] = json!({ "n": n.to_string() });
    }
    json!({ "changes": [change] })
}

fn set(expected: Option<i64>, n: i64) -> Json {
    update(expected, &json!({ "n": n.to_string() }))
}

#[test]
fn of_two_clients_with_the_same_old_value_one_wins() {
    let shop = Shop::start("one-wins");
    let mut now = 0;
    for _ in 0..ROUNDS {
        let new = [now + 1, now + 2];
        let bodies = new.map(|n| set(Some(now), n));
        let answers = shop.write_together(None, [&bodies[0], &bodies[1]]);
        let winner = answers.iter().position(Answer::is_saved);
        let winner = winner.unwrap_or_else(|| panic!("nobody won: {answers:?}"));
        assert!(answers[1 - winner].is_changed(), "{answers:?}");
        now = new[winner];
        assert_eq!(shop.n(), now);
    }
}

/// In each round, all clients start with the same old value. So they always disturb each other, also on a
/// computer that runs them one after the other.
#[test]
fn additions_of_many_clients_are_all_in_the_sum() {
    let shop = Shop::start("sum");
    // Returns the number of refused tries.
    let add = |mut old: i64| {
        for refused in 0..CLIENTS {
            let answer = shop.write(&set(Some(old), old + 1));
            if answer.is_saved() {
                return refused;
            }
            assert!(answer.is_changed(), "{answer:?}");
            old = shop.n();
        }
        panic!("more tries than additions in this round");
    };
    for round in 0..ADDITIONS {
        let old = shop.n();
        assert_eq!(old, i64::try_from(round * CLIENTS).unwrap());
        let refused: usize = thread::scope(|scope| {
            let threads = [(); CLIENTS].map(|()| scope.spawn(|| add(old)));
            threads.into_iter().map(|thread| thread.join().unwrap()).sum()
        });
        assert!(refused >= CLIENTS - 1, "only one client can win with the first value: {refused}");
    }
    assert_eq!(shop.n(), i64::try_from(CLIENTS * ADDITIONS).unwrap());
}

/// This is the rule of the API without `expected`: the later write replaces the earlier one.
#[test]
fn without_old_values_both_writes_are_saved() {
    let shop = Shop::start("both");
    for round in 0..ROUNDS {
        let new = [1, 2].map(|n| i64::try_from(round).unwrap() * 2 + n);
        let bodies = new.map(|n| set(None, n));
        let answers = shop.write_together(None, [&bodies[0], &bodies[1]]);
        assert!(answers.iter().all(Answer::is_saved), "{answers:?}");
        assert!(new.contains(&shop.n()), "{new:?}");
    }
}

#[test]
fn changes_of_different_fields_both_stay() {
    let shop = Shop::start("fields");
    for round in 1..=ROUNDS {
        let (n, note) = (i64::try_from(round).unwrap(), json!(format!("note {round}")));
        let bodies = [set(None, n), update(None, &json!({ "note": note }))];
        let answers = shop.write_together(None, [&bodies[0], &bodies[1]]);
        assert!(answers.iter().all(Answer::is_saved), "{answers:?}");
        assert_eq!(shop.record(), (n, note));
    }
}

#[test]
fn a_repeated_write_gets_its_first_answer_also_after_another_change() {
    let shop = Shop::start("repeat");
    let send = |key: &str, body: &Json| shop.post("/v1/write", Some(key), body);
    let first_key = "cmFjZS1maXJzdC1rZXktMQ";
    let body = set(Some(0), 1);
    let first = send(first_key, &body);
    assert!(first.is_saved() && !first.is_replay, "{first:?}");
    assert!(shop.write(&set(Some(1), 5)).is_saved());
    let again = send(first_key, &body);
    assert!(again.is_saved() && again.is_replay, "{again:?}");
    assert_eq!(again.body, first.body);
    assert_eq!(shop.n(), 5);

    // A refused write does not use its key.
    let second_key = "cmFjZS1zZWNvbmQta2V5LTI";
    let body = set(Some(7), 8);
    for _ in 0..2 {
        let refused = send(second_key, &body);
        assert!(refused.is_changed() && !refused.is_replay, "{refused:?}");
    }
    assert!(shop.write(&set(Some(5), 7)).is_saved());
    let saved = send(second_key, &body);
    assert!(saved.is_saved() && !saved.is_replay, "{saved:?}");
    assert_eq!(shop.n(), 8);
}

/// The second request must get the answer of the first one. If the server compared before it looked for
/// the key, the second one would get `record_changed`.
#[test]
fn the_same_write_two_times_at_once_is_saved_once() {
    let shop = Shop::start("same-key");
    for round in 0..ROUNDS {
        let old = i64::try_from(round).unwrap();
        let body = set(Some(old), old + 1);
        let key = format!("cmFjZS1zYW1lLWtleS0{round:04}");
        let answers = shop.write_together(Some(&key), [&body, &body]);
        assert!(answers.iter().all(Answer::is_saved), "{answers:?}");
        assert_eq!(answers[0].body, answers[1].body);
        assert_eq!(answers.iter().filter(|answer| answer.is_replay).count(), 1, "{answers:?}");
        assert_eq!(shop.n(), old + 1);
    }
}

/// A client that got no answer does not know if its write was saved. It counts the addition as unknown
/// and does not run it again.
#[test]
fn lost_answers_never_change_the_sum_by_more_than_their_number() {
    let shop = Shop::start("lost");
    // Returns `true` when the addition is saved, and `false` when nobody knows.
    let add = |client: usize, addition: usize| {
        let is_cut = addition % 4 == client % 4;
        for attempt in 0..TRIES {
            let old = shop.n();
            let body = set(Some(old), old + 1);
            // Each try has another body, so it needs another key.
            let key = format!("bG9zdC1hbnN3ZXI-{client:02}-{addition:03}-{attempt:03}");
            if is_cut {
                shop.send(&mut shop.connect(), "/v1/write", Some(&key), &body);
                return false;
            }
            let answer = shop.post("/v1/write", Some(&key), &body);
            if answer.is_saved() {
                assert!(!answer.is_replay, "{answer:?}");
                return true;
            }
            assert!(answer.is_changed(), "{answer:?}");
        }
        panic!("more tries than additions");
    };
    let saved: usize = thread::scope(|scope| {
        let add = &add;
        let threads: Vec<_> = (0..CLIENTS)
            .map(|client| {
                scope
                    .spawn(move || (0..ADDITIONS).filter(|addition| add(client, *addition)).count())
            })
            .collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).sum()
    });
    let unknown = CLIENTS * ADDITIONS - saved;
    assert_eq!(unknown, CLIENTS * ADDITIONS / 4);
    let sum = usize::try_from(shop.stop_and_read()).unwrap();
    assert!((saved..=saved + unknown).contains(&sum), "{saved} + {unknown}: {sum}");
}
