//! Checks a real `lobster serve` with the cases in `tests/conformance`. The README there has the form.

#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use common::TestDir;
use serde_json::{Value as Json, json};

const MEMBERS: [&str; 11] = [
    "name", "method", "path", "token", "signed", "json", "parts", "headers", "raw", "times",
    "answer",
];
const ANSWER_MEMBERS: [&str; 8] =
    ["status", "code", "json", "has", "lacks", "headers", "text", "same_as"];
const ERROR_MEMBERS: [&str; 7] = ["code", "message", "hint", "start", "end", "position", "detail"];

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance")
}

fn read_json(name: &str) -> Json {
    let text = fs::read_to_string(dir().join(name)).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn list(json: &Json) -> &[Json] {
    json.as_array().map_or(&[], Vec::as_slice)
}

fn run(args: &[&str]) -> String {
    let output = common::lobster().args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[derive(Clone, PartialEq, Debug)]
struct Answer {
    status: u16,
    /// The names in small letters.
    headers: BTreeMap<String, String>,
    body: String,
}

struct Server {
    address: String,
    tokens: HashMap<String, String>,
    /// The keys with which the people sign.
    keys: HashMap<String, Ed25519KeyPair>,
    /// These two go away at the end in this order.
    _program: common::Server,
    _dir: TestDir,
}

impl Server {
    /// Starts a server with the data of `setup.json`, and with `more` changes.
    fn start(name: &str, options: &[Json], more: &[Json]) -> Self {
        let dir = common::directory(&format!("conformance-{name}"));
        let path = dir.join("shop.lobster");
        let db = path.to_str().unwrap();
        run(&["new", db]);
        let setup = read_json("setup.json");
        let changes: Vec<_> = list(&setup["changes"]).iter().chain(more).collect();
        let file = dir.join("setup.json");
        fs::write(&file, json!({ "changes": changes }).to_string()).unwrap();
        run(&["schema", "apply", db, "--file", file.to_str().unwrap()]);
        let options = list(&setup["options"]).iter().chain(options);
        let child = common::lobster()
            .args(["serve", db, "--listen", "127.0.0.1:0"])
            .args(options.map(|option| option.as_str().unwrap()))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut program = common::Server(child);
        let mut log = BufReader::new(program.stderr.take().unwrap()).lines();
        let address = loop {
            let line = log.next().expect("the server did not start").unwrap();
            if let Some((_, rest)) = line.split_once("http://") {
                break rest.split('"').next().unwrap().to_owned();
            }
        };
        std::thread::spawn(move || log.for_each(drop));
        let (tokens, keys) = (HashMap::new(), HashMap::new());
        let mut server = Self { address, tokens, keys, _program: program, _dir: dir };
        for (name, role) in setup["tokens"].as_object().unwrap() {
            let notes = setup["knowledge"][name].as_str().unwrap_or("none");
            let role = role.as_str().unwrap();
            let mut args = vec!["user", "add", db, name, "--role", role, "--knowledge", notes];
            if list(&setup["people"]).contains(&json!(name)) {
                args.push("--person");
                server.join(name, &run(&args));
            } else {
                server.tokens.insert(name.clone(), run(&args));
            }
        }
        server
    }

    /// Makes the keys of a person as the contract says, with nothing from the program.
    fn join(&mut self, name: &str, password: &str) {
        let mut bytes = [0; 64];
        SystemRandom::new().fill(&mut bytes).unwrap();
        let token = format!("lob_{}", hex(&bytes[..32]));
        let keys = Ed25519KeyPair::from_seed_unchecked(&bytes[32..]).unwrap();
        let body = json!({
            "password": password,
            "computer": "test",
            "key_sha256": hex(digest(&SHA256, token.as_bytes()).as_ref()),
            "confirm_key": hex(keys.public_key().as_ref()),
        });
        let answer = self.send(&json!({ "path": "/v1/join", "json": body }));
        assert_eq!(answer.status, 200, "{}", answer.body);
        self.tokens.insert(name.to_owned(), token);
        self.keys.insert(name.to_owned(), keys);
    }

    /// The header with the signature of the person who sends the case.
    fn sign(&self, case: &Json, body: &str) -> String {
        let name = case["token"].as_str().unwrap();
        let answer = self.send(&json!({ "path": "/v1/sign", "token": name }));
        let to_sign: Json = serde_json::from_str(&answer.body).unwrap();
        let [instance, value] = ["instance", "value"].map(|part| to_sign[part].as_str().unwrap());
        let (path, hash) = (case["path"].as_str().unwrap(), digest(&SHA256, body.as_bytes()));
        let text = format!(
            "lobster-signature-1\n{instance}\n{value}\nPOST {path}\n{}\n",
            hex(hash.as_ref())
        );
        format!("{value}.{}", hex(self.keys[name].sign(text.as_bytes()).as_ref()))
    }

    fn fill(&self, text: &str) -> String {
        let port = self.address.rsplit(':').next().unwrap();
        let mut text = text.replace("$PORT", port);
        for (name, token) in &self.tokens {
            text = text.replace(&format!("$TOKEN({name})"), token);
        }
        text
    }

    /// The bytes of the request of a case.
    fn request(&self, case: &Json) -> String {
        let mut body = case.get("json").map(Json::to_string).unwrap_or_default();
        for part in list(&case["parts"]) {
            if let Some(text) = part.as_str() {
                body.push_str(text);
            } else {
                let times = usize::try_from(part["times"].as_u64().unwrap()).unwrap();
                body.push_str(&part["repeat"].as_str().unwrap().repeat(times));
            }
        }
        let mut headers = vec![("Connection", "close".to_owned())];
        if case.get("json").is_some() {
            headers.push(("Content-Type", "application/json".to_owned()));
        }
        if let Some(token) = case["token"].as_str() {
            headers.push(("Authorization", format!("Bearer {}", self.tokens[token])));
        }
        if case["signed"] == true {
            headers.push(("Lobster-Signature", self.sign(case, &body)));
        }
        let given = list(&case["headers"]);
        let own = [("Host", self.address.clone()), ("Content-Length", body.len().to_string())];
        for (name, value) in own {
            if !given.iter().any(|header| header[0] == name) {
                headers.push((name, value));
            }
        }
        for header in given {
            if let Some(value) = header[1].as_str() {
                headers.push((header[0].as_str().unwrap(), self.fill(value)));
            }
        }
        let method = case["method"].as_str().unwrap_or("POST");
        let path = self.fill(case["path"].as_str().unwrap());
        let headers: String =
            headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
        format!("{method} {path} HTTP/1.1\r\n{headers}\r\n{body}")
    }

    fn send(&self, case: &Json) -> Answer {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
        // The server can answer before it has all of the body.
        let _ = stream.write_all(self.request(case).as_bytes());
        let mut bytes = Vec::new();
        let mut part = [0; 4096];
        loop {
            match stream.read(&mut part) {
                Ok(0) => break,
                Ok(n) => bytes.extend_from_slice(&part[..n]),
                // A signal can stop a read that has a time limit.
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let text = String::from_utf8(bytes).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").expect("the server gave no answer");
        let mut lines = head.lines();
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers = lines.map(|line| line.split_once(": ").unwrap());
        let headers = headers.map(|(name, value)| (name.to_lowercase(), value.to_owned()));
        let headers: BTreeMap<_, _> = headers.collect();
        let is_chunked = headers.get("transfer-encoding").is_some_and(|value| value == "chunked");
        let body = if is_chunked { join_chunks(body) } else { body.to_owned() };
        Answer { status, headers, body }
    }
}

fn join_chunks(mut rest: &str) -> String {
    let mut body = String::new();
    loop {
        let (size, after) = rest.split_once("\r\n").expect("the answer is not complete");
        let size = usize::from_str_radix(size, 16).unwrap();
        if size == 0 {
            return body;
        }
        body.push_str(&after[..size]);
        rest = &after[size + 2..];
    }
}

/// Compares with the marks `$count`, `$text` and `$any`. With `is_part`, objects can have more members.
fn fits(wanted: &Json, got: &Json, is_part: bool) -> bool {
    match (wanted, got) {
        (Json::String(mark), _) if mark == "$any" => true,
        (Json::String(mark), _) if mark == "$count" => got.is_u64(),
        (Json::String(mark), _) if mark == "$text" => {
            got.as_str().is_some_and(|text| !text.is_empty())
        }
        (Json::Object(wanted), Json::Object(got)) => {
            let one = |(name, wanted): (&String, &Json)| {
                got.get(name).is_some_and(|got| fits(wanted, got, is_part))
            };
            (is_part || wanted.len() == got.len()) && wanted.iter().all(one)
        }
        (Json::Array(wanted), Json::Array(got)) => {
            wanted.len() == got.len() && wanted.iter().zip(got).all(|(a, b)| fits(a, b, is_part))
        }
        _ => wanted == got,
    }
}

/// An error has only the members of the contract.
fn is_error(body: &Json) -> bool {
    let has_known = |error: &serde_json::Map<String, Json>| {
        error.contains_key("message")
            && error.keys().all(|name| ERROR_MEMBERS.contains(&name.as_str()))
    };
    body.as_object().is_some_and(|body| body.len() == 1)
        && body["error"].as_object().is_some_and(has_known)
}

/// What is wrong with the answer.
fn problems(wanted: &Json, got: &Answer) -> Vec<String> {
    let mut found = Vec::new();
    let mut check = |is_right: bool, what: &str| {
        if !is_right {
            found.push(what.to_owned());
        }
    };
    check(wanted["status"] == got.status, "status");
    let header = |name: &str| got.headers.get(name).map(String::as_str);
    check(header("cache-control") == Some("no-store"), "header cache-control");
    check(header("x-content-type-options") == Some("nosniff"), "header x-content-type-options");
    check(header("lobster-api-version") == Some("1"), "header lobster-api-version");
    let is_id = |id: &str| id.len() == 32 && id.bytes().all(|b| b"0123456789abcdef".contains(&b));
    check(header("lobster-request-id").is_some_and(is_id), "header lobster-request-id");
    check(!got.headers.keys().any(|name| name.starts_with("access-control")), "a CORS header");

    let body: Json = serde_json::from_str(&got.body).unwrap_or_default();
    if got.status >= 400 {
        check(is_error(&body), "the form of the error");
        check(wanted.get("code").is_none_or(|code| *code == body["error"]["code"]), "code");
    }
    check(wanted.get("json").is_none_or(|wanted| fits(wanted, &body, false)), "json");
    check(wanted.get("has").is_none_or(|wanted| fits(wanted, &body, true)), "has");
    check(wanted.get("text").is_none_or(|wanted| *wanted == got.body.as_str()), "text");
    for path in list(&wanted["lacks"]) {
        let path = format!("/{}", path.as_str().unwrap().replace('.', "/"));
        check(body.pointer(&path).is_none(), &format!("it has {path}"));
    }
    for (name, wanted) in wanted["headers"].as_object().into_iter().flatten() {
        let got = header(name).map_or(Json::Null, Json::from);
        check(fits(wanted, &got, false), &format!("header {name}"));
    }
    found
}

/// The answer without the parts that are different each time.
fn stable(mut answer: Answer) -> Answer {
    for name in ["date", "lobster-request-id"] {
        answer.headers.remove(name);
    }
    answer
}

/// The answer without the version of the schema, which is another one on each server.
fn without_version(case: &Json, mut answer: Answer) -> Answer {
    if case["path"].as_str().is_some_and(|path| path.starts_with("/v1/schema"))
        && let Ok(body) = serde_json::from_str::<Json>(&answer.body)
        && let Some(version) = body["version"].as_str()
    {
        answer.body = answer.body.replacen(version, "$version", 1);
    }
    answer
}

/// The answer with a mark in place of the id that the client sent. An error can repeat it.
fn without_id(case: &Json, answer: &Answer) -> Answer {
    let in_body = case["json"].pointer("/changes/0/id").and_then(Json::as_str);
    let in_path = || case["path"].as_str()?.split_once("id=")?.1.split('&').next();
    let mut answer = answer.clone();
    let in_line = || case["parts"][0].as_str()?.rsplit_once(r#""id": ""#)?.1.split('"').next();
    if let Some(id) = in_body.or_else(in_path).or_else(in_line) {
        for word in ["record", "orders"] {
            answer.body = answer.body.replace(&format!("{word} {id}"), &format!("{word} $id"));
        }
    }
    answer
}

/// A wrong name of a member must not make a case weaker.
fn check_members(case: &Json) {
    for (object, known) in [(case, &MEMBERS[..]), (&case["answer"], &ANSWER_MEMBERS[..])] {
        for name in object.as_object().unwrap().keys() {
            assert!(known.contains(&name.as_str()), "{}: unknown member {name}", case["name"]);
        }
    }
}

fn check_file(name: &str) {
    let file = read_json(&format!("{name}.json"));
    let options = list(&file["options"]);
    let server = Server::start(name, options, &[]);
    let other = file.get("other");
    let other = other.map(|more| Server::start(&format!("{name}-other"), options, list(more)));
    let mut earlier: HashMap<&str, Answer> = HashMap::new();
    let mut failures = Vec::new();
    for case in list(&file["cases"]) {
        check_members(case);
        for _ in 1..case["times"].as_u64().unwrap_or(1) {
            server.send(case);
        }
        let got = server.send(case);
        let mut wrong = problems(&case["answer"], &got);
        let got = stable(got);
        let without_id = without_id(case, &got);
        if let Some(same) = case["answer"]["same_as"].as_str()
            && earlier[same] != without_id
        {
            wrong.push(format!("not the same as '{same}': {:?}", earlier[same]));
        }
        if let Some(other) = &other {
            let second = without_version(case, stable(other.send(case)));
            if second != without_version(case, got.clone()) {
                wrong.push(format!("hidden data changes the answer: {second:?}"));
            }
        }
        let name = case["name"].as_str().unwrap();
        if !wrong.is_empty() {
            let mut shown = format!("{got:?}");
            shown.truncate(shown.floor_char_boundary(700));
            failures.push(format!("{name}: {}\n    {shown}", wrong.join("; ")));
        }
        assert!(earlier.insert(name, without_id).is_none(), "two cases have the name '{name}'");
    }
    assert!(!earlier.is_empty());
    assert!(failures.is_empty(), "{name}.json\n{}", failures.join("\n"));
}

macro_rules! files {
    ($($name:ident)*) => {
        $(#[test]
        fn $name() {
            check_file(stringify!($name));
        })*

        /// A new file cannot stay without a test.
        #[test]
        fn each_file_has_a_test() {
            let names = fs::read_dir(dir()).unwrap();
            let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
            let mut found: Vec<_> = names
                .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
                .filter(|name| name != "setup")
                .collect();
            found.sort();
            assert_eq!(found, [$(stringify!($name)),*]);
        }
    };
}

/// Another repository copies the files. With the sums, it sees when a copy is not complete or changed.
#[test]
fn the_manifest_has_each_file() {
    let read = |name: &str| fs::read_to_string(dir().join(name)).unwrap();
    let names = fs::read_dir(dir()).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|name| name != "SHA256SUMS").collect();
    names.sort();
    let sums = names.iter().map(|name| {
        let sum = digest(&SHA256, read(name).as_bytes());
        format!("{}  {name}\n", hex(sum.as_ref()))
    });
    let help = "a file changed: raise the second number in VERSION, and write SHA256SUMS again as in \
                the README";
    assert_eq!(read("SHA256SUMS"), sums.collect::<String>(), "{help}");
    let version = read("VERSION");
    let (api, count) = version.trim_end().split_once('.').unwrap();
    assert!(count.parse::<u32>().is_ok(), "{version}");
    let contract = fs::read_to_string(dir().join("../../docs/api/openapi.yaml")).unwrap();
    assert!(contract.contains(&format!("\n  version: \"{api}\"\n")), "{version}");
}

files!(add_fields connection expected export files hidden hidden_schema labels language load memory pattern rate rename repeat request_check requests schema tokens values);
