//! `honk app-link`, the connection of the desktop app to a database on another computer.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::Ordering;

use common::secure::Secure;
use common::shop::{HOST, Shop, false_server, text, until};
use common::typed::RING;
use common::{Server, honk};
use rustix::process::{Signal, kill_process};
use serde_json::{Value as Json, json};

/// The desktop app with `honk app-link`.
struct App {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl App {
    fn start(shop: &Shop, role: &str, more: &[&str]) -> Self {
        let mut app = Self::program(shop, &[&["app-link", HOST], more].concat());
        let token = text(&fs::read(shop.dir.join(role)).unwrap());
        app.send(&json!({ "token": token.trim() }), b"");
        shop.carry(&app.child);
        app
    }

    fn program(shop: &Shop, args: &[&str]) -> Self {
        Self::of(shop.command(args).stdin(Stdio::piped()))
    }

    fn of(command: &mut Command) -> Self {
        let mut child = command.spawn().unwrap();
        let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
        let mut app = Self { child, input, output: BufReader::new(output) };
        assert_eq!(app.next().0["version"], env!("CARGO_PKG_VERSION"));
        app
    }

    /// With the token of this role.
    fn open(shop: &Shop, role: &str) -> Self {
        Self::start(shop, role, &[])
    }

    fn send(&mut self, head: &Json, body: &[u8]) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{head}").unwrap();
        input.write_all(body).unwrap();
    }

    /// The next frame, with its body. The link also says when it reached the server.
    fn next(&mut self) -> (Json, Vec<u8>) {
        let mut head = self.line();
        if head["done"] == "server" {
            head = self.line();
        }
        let mut body = vec![0; head["bytes"].as_u64().unwrap() as usize];
        self.output.read_exact(&mut body).unwrap();
        (head, body)
    }

    fn line(&mut self) -> Json {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect(&line)
    }

    fn ask(&mut self, call: &Json, body: &[u8]) -> (Json, Vec<u8>) {
        self.send(&json!({ "n": 1, "call": call, "bytes": body.len() }), body);
        self.next()
    }

    /// The end, with the text of `ssh` and of this program.
    fn end(mut self) -> (bool, String) {
        drop(self.input.take());
        let output = self.child.wait_with_output().unwrap();
        (output.status.success(), text(&output.stderr))
    }
}

#[test]
fn the_app_reads_and_writes_through_its_link() {
    let shop = Shop::new("link", &[]);
    let mut app = App::open(&shop, "write");
    assert_eq!(app.next().0["ready"]["token"]["role"], "write");
    let words = shop.words().join(" ");
    let token = text(&fs::read(shop.dir.join("write")).unwrap());
    assert!(
        words.contains("NumberOfPasswordPrompts=1") && words.contains("StrictHostKeyChecking=ask")
    );
    assert!(!words.contains(token.trim()));
    // Each question of `ssh` goes to this program, and never to a terminal or a window.
    let asks = format!("force{}\n", env!("CARGO_BIN_EXE_honk"));
    assert_eq!(fs::read_to_string(shop.dir.join("asks")).unwrap(), asks);
    let line = fs::read(format!("/proc/{}/cmdline", app.child.id()));
    assert!(!line.is_ok_and(|line| text(&line).contains(token.trim())));

    let (head, body) = app.ask(&json!("query"), br#"{"query":"orders | sort id | select name"}"#);
    let answer: Json = serde_json::from_slice(&body).unwrap();
    assert_eq!((&head["n"], &head["status"]), (&json!(1), &json!(200)));
    assert_eq!(answer["rows"], json!([["Bo"], ["Cy"], ["D,e"]]));
    let (head, body) = app.ask(&json!("query"), br#"{"query":"orders | whre"}"#);
    assert_eq!(head["status"], 400);
    assert!(text(&body).contains("\"start\":9"), "{}", text(&body));
    assert!(text(&app.ask(&json!("schema"), b"").1).contains("\"orders\""));

    // Many at one time. Each answer has the number of its request.
    for n in 2..=8 {
        let body = format!(r#"{{"query":"orders | take 1 | select n = {n}"}}"#);
        app.send(&json!({ "n": n, "call": "query", "bytes": body.len() }), body.as_bytes());
    }
    for _ in 2..=8 {
        let (head, body) = app.next();
        let answer: Json = serde_json::from_slice(&body).unwrap();
        assert_eq!(answer["rows"][0][0].as_str().unwrap(), head["n"].to_string());
    }

    let change = |op: &str| {
        format!(
            r#"{{"changes":[{{"op":"{op}","collection":"orders","id":"1","expected":{{"name":"Bo"}}}}]}}"#
        )
    };
    let (head, _) = app.ask(&json!("write"), change("purge").as_bytes());
    assert!(head["error"].as_str().unwrap().contains("only add, change and delete"), "{head}");
    assert_eq!(head["is_unknown"], false);
    assert_eq!(app.ask(&json!("write"), change("delete").as_bytes()).0["status"], 200);
    // The same change again finds no record, so it saves nothing.
    assert_ne!(app.ask(&json!("write"), change("delete").as_bytes()).0["status"], 200);
    let history = app.ask(&json!("history"), br#"{"collection":"orders","id":"1"}"#);
    assert!(text(&history.1).contains(r#""changes":[{"#), "{history:?}");

    let file = shop.dir.join("out.csv");
    let export = |steps: &Json| {
        json!({ "export": {
            "path": file, "kind": "csv", "name": "Orders", "steps": steps, "zone": "UTC"
        } })
    };
    let query = br#"{"query":"orders | sort id"}"#;
    assert_eq!(app.ask(&export(&json!(["drop total"])), query).0["status"], 200);
    assert_eq!(fs::read_to_string(&file).unwrap(), "id,name\n2,Cy\n3,\"D,e\"\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    // It never replaces a file.
    assert!(app.ask(&export(&json!([])), query).0["error"].is_string());
    assert!(fs::read_to_string(&file).unwrap().starts_with("id,name\n"));
    let (is_good, errors) = app.end();
    assert!(is_good && errors.is_empty(), "{errors}");
    shop.is_clean();
}

#[test]
fn the_link_ends_with_the_app_and_never_asks() {
    let shop = Shop::new("ends", &[]);
    let mut app = App::open(&shop, "read");
    app.next();
    app.child.kill().unwrap();
    app.child.wait().unwrap();
    shop.is_clean();

    // The app goes away before it gives the token.
    assert!(!App::program(&shop, &["app-link", HOST]).end().0);
    assert!(!shop.dir.join("words").exists());

    let mut app = App::open(&shop, "read");
    app.next();
    kill_process(shop.ssh(), Signal::KILL).unwrap();
    let ended = app.next().0["ended"].to_string();
    assert!(ended.contains("the SSH connection to anna@db.example.com:2222 ended"), "{ended}");
    app.end();
    shop.is_clean();

    let mut app = App::open(&shop, "admin");
    assert_eq!(
        app.next().0["ready"]["token"]["role"],
        "write",
        "no more rights than the app needs"
    );
    app.end();
    shop.is_clean();

    // Nothing after a frame of another form counts.
    let mut app = App::open(&shop, "read");
    app.next();
    app.send(&json!({ "n": 1, "call": "backup" }), b"");
    assert!(!app.end().0);
    shop.is_clean();

    // At a terminal, or with its output in a file, it has nobody to talk to.
    let output = shop.command(&["app-link", HOST]).output().unwrap();
    assert!(text(&output.stderr).contains("only for the desktop app"), "{output:?}");
    assert!(!shop.dir.join("words").exists());
}

#[test]
fn the_link_says_when_nobody_knows_if_a_change_was_saved() {
    let mut shop = Shop::empty("unknown");
    // Its answer is good for `info`. For a change, the connection ends before the answer.
    let info = br#"{"token":{"role":"write"}}"#;
    let asked = false_server(&mut shop, "HTTP/1.1 200 OK\r\nContent-Length: 26", info, 1);
    let mut app = App::start(&shop, "read", &[]);
    assert_eq!(app.next().0["ready"]["token"]["role"], "write");
    shop.is_silent.store(true, Ordering::SeqCst);
    let before = asked.load(Ordering::SeqCst);
    let insert = br#"{"changes":[{"op":"insert","collection":"a","record":{}}]}"#;
    let (head, _) = app.ask(&json!("write"), insert);
    assert_eq!(head["is_unknown"], true, "{head}");
    assert_eq!(asked.load(Ordering::SeqCst), before + 1, "it was sent again");
    app.end();
    shop.is_clean();
}

/// Starts `honk app-ring`, and reads its version.
fn app_ring(shop: &Shop) -> App {
    let mut child = shop.command(&["app-ring"]).stdin(Stdio::piped()).spawn().unwrap();
    let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
    let mut ring = App { child, input, output: BufReader::new(output) };
    assert_eq!(ring.next().0["version"], env!("CARGO_PKG_VERSION"));
    ring
}

#[test]
fn one_password_opens_the_key_ring_for_the_app() {
    let home = Secure::with("app-ring", &["--socket", "run"]);
    let shop = &home.shop;
    let mut ring = app_ring(shop);
    let mut say = |body: Json| {
        ring.send(&body, b"");
        ring.next().0
    };
    assert_eq!(say(json!("list"))["servers"], json!([]), "no key ring");
    home.join_admin();
    let invited = text(&shop.finish(&["user", "add", "db", "bo", "--person", "--role", "read"]));
    let here = format!("unix:{}", shop.dir.join("run").display());
    let add = ["login", "add", &here, "--computer", "laptop", "--name", "bo"];
    let joined = home.types(&add, &[RING, invited.lines().last().unwrap().trim()]);
    assert!(joined.status.success(), "{joined:?}");
    let far = json!({ "address": HOST, "port": 7600, "name": "ada" });
    let near = json!({ "address": here, "port": null, "name": "bo" });
    assert_eq!(say(json!("list"))["servers"], json!([far, near]));

    let open = |of: &Json, password: Json| {
        let mut open = of.clone();
        open["password"] = password;
        json!({ "open": open })
    };
    assert_eq!(say(open(&far, Json::Null))["locked"], true);
    let wrong = say(open(&far, json!("another \" password")));
    assert_eq!(wrong["wrong"], "the password of the key ring is wrong");
    assert_eq!(say(open(&far, Json::Null))["locked"], true);
    let first = say(open(&far, json!(RING)))["token"].clone();
    let second = say(open(&near, Json::Null))["token"].clone();
    assert!(first.as_str().unwrap().starts_with("hnk_") && first != second);
    let mut nobody = far.clone();
    nobody["name"] = "eve".into();
    let nobody = say(open(&nobody, Json::Null));
    assert!(nobody["wrong"].as_str().unwrap().contains("does not have this user"), "{nobody}");

    // The link takes the certificate from the key ring. In a window, an admin has the rights of a writer.
    let mut app = App::program(shop, &["app-link", HOST, "--login", "ada"]);
    app.send(&json!({ "token": first }), b"");
    shop.carry(&app.child);
    assert_eq!(app.next().0["ready"]["token"]["role"], "write");
    let (head, _) = app.ask(&json!("query"), br#"{"query":"orders"}"#);
    assert_eq!(head["status"], 200);
    app.end();
    // A server on this computer needs no ssh.
    let mut app = App::program(shop, &["app-link", "--login", "bo", "--", &here]);
    app.send(&json!({ "token": second }), b"");
    assert_eq!(app.next().0["ready"]["token"]["role"], "read");
    assert!(!shop.dir.join("words").exists());
    app.end();

    // After a new password, the old one opens nothing any more.
    let new = "another marker of the ring 2";
    let changed = home.types(&["login", "password"], &[RING, new, new]);
    assert!(changed.status.success(), "{changed:?}");
    assert_eq!(say(open(&far, Json::Null))["locked"], true);
    assert_ne!(say(open(&far, json!(new)))["token"], first);
    // A request of another form ends the program.
    ring.send(&json!({ "sign": far }), b"");
    let mut rest = String::new();
    assert_eq!(ring.output.read_to_string(&mut rest).unwrap(), 0, "{rest}");
    ring.end();
}

/// Asks a server directly. Returns the first frame after the token.
fn direct(shop: &Shop, more: &[&str]) -> Json {
    let (host, port) = shop.address.rsplit_once(':').unwrap();
    let to = format!("tcp://{host}");
    let mut app = App::program(shop, &[&["app-link", &to, "--server-port", port], more].concat());
    let token = text(&fs::read(shop.dir.join("write")).unwrap());
    app.send(&json!({ "token": token.trim() }), b"");
    let head = app.next().0;
    app.end();
    assert!(!shop.dir.join("words").exists(), "no ssh");
    head
}

#[test]
fn a_server_without_ssh_needs_a_known_certificate() {
    let shop = &Secure::with("direct", &[]).shop;
    let direct = |more: &[&str]| direct(shop, more);
    let first = direct(&[]);
    let print = first["unknown"]["server"]["fingerprint"].as_str().unwrap().to_owned();
    assert_eq!(first["unknown"]["server"]["is_changed"], false, "{first}");
    let good = direct(&["--known", &print]);
    assert_eq!((&good["ready"]["token"]["role"], &good["known"]), (&json!("write"), &json!(print)));
    let changed = direct(&["--known", &"0".repeat(64)]);
    assert_eq!(changed["unknown"]["server"], json!({"fingerprint": print, "is_changed": true}));
    let file = direct(&["--server-cert", "cert"]);
    assert_eq!(file["ready"]["token"]["role"], "write", "{file}");
}

#[test]
fn a_server_without_encryption_is_only_good_at_this_computer() {
    let shop = Shop::new("plain", &[]);
    let good = direct(&shop, &[]);
    assert_eq!((&good["ready"]["token"]["role"], &good["known"]), (&json!("write"), &Json::Null));
    // It had a certificate before, so this can be another program.
    let bad = direct(&shop, &["--known", &"0".repeat(64)]);
    assert!(bad["ended"].as_str().unwrap().contains("has none now"), "{bad}");
}

/// The way of a new person: the computer has no settings of `ssh` and knows no server. `ssh` takes the home folder from
/// the account and not from `HOME`, so run it as a person without `~/.ssh`:
/// `cargo test -p honk-cli --test app_link a_new_person -- --ignored`
#[test]
#[ignore = "needs an SSH server, and an account without ~/.ssh"]
fn a_new_person_connects_with_a_key_and_a_checked_fingerprint() {
    let shop = Shop::new("new-person", &[]);
    let run = |program: &str, words: &[&str]| {
        let output = Command::new(program).args(words).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        text(&output.stdout).trim().to_owned()
    };
    let path = |name: &str| shop.dir.join(name).to_str().unwrap().to_owned();
    for key in ["host", "person"] {
        run("ssh-keygen", &["-q", "-t", "ed25519", "-N", "", "-f", &path(key)]);
    }
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let settings = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\n\
         PidFile none\nUsePAM no\nPasswordAuthentication no\n",
        path("host"),
        path("person.pub")
    );
    fs::write(path("sshd_config"), settings).unwrap();
    let sshd = Command::new("/usr/sbin/sshd").args(["-D", "-f", &path("sshd_config")]).spawn();
    let _sshd = Server(sshd.unwrap());
    until("sshd", || TcpStream::connect(("127.0.0.1", port)).is_ok());

    let to = format!("ssh://{}@127.0.0.1:{port}", run("id", &["-un"]));
    let server = shop.address.rsplit_once(':').unwrap().1;
    let key = path("person");
    let connect = |more: &[&str]| {
        let all = ["app-link", &to, "--server-port", server, "--ssh-key", &key];
        let mut command = honk();
        command.args([&all, more].concat()).env("HOME", shop.dir.join("empty"));
        command.env("PATH", std::env::var_os("PATH").unwrap());
        let mut app = App::of(command.stdin(Stdio::piped()).stdout(Stdio::piped()));
        let token = text(&fs::read(shop.dir.join("write")).unwrap());
        app.send(&json!({ "token": token.trim() }), b"");
        let head = app.next().0;
        app.end();
        head
    };
    let first = connect(&[]);
    let print = first["unknown"]["computer"]["fingerprint"].as_str().unwrap();
    let shown = run("ssh-keygen", &["-l", "-f", &path("host.pub")]);
    assert!(shown.contains(print), "{shown}");
    // Another computer than the one that the person checked.
    let other = connect(&["--trust", "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"]);
    assert!(other["ready"].is_null(), "{other}");
    let good = connect(&["--trust", print]);
    assert_eq!(good["ready"]["token"]["role"], "write", "{good}");
    // Now the computer is known.
    let good = connect(&[]);
    assert_eq!(good["ready"]["token"]["role"], "write", "{good}");
}

/// The secret can be the password of the person at the server, or the passphrase of a key here. `sudo` at the server gets
/// only the first one, also when nobody selected the key.
#[test]
fn a_passphrase_never_reaches_the_server() {
    let shop = Shop::empty("passphrase");
    // It is `ssh` and the server: the question, and then a `sudo` that needs a password.
    let false_ssh = r#"#!/bin/sh
case "$*" in *-V*) exit 0 ;; esac
echo "$*" >>"$HERE/calls"
question=$(/bin/cat "$HERE/question")
test -z "$question" || "$SSH_ASKPASS" "$question" >"$HERE/answer" || exit 255
case "$*" in
  *"sudo -S"*) /bin/cat >"$HERE/sudo"; echo hnk_made ;;
  *) /bin/cat >"$HERE/input"; echo "sudo: a password is required" >&2; exit 1 ;;
esac
"#;
    common::shop::program(&shop.dir.join("bin/ssh"), false_ssh);
    fs::write(shop.dir.join("id_ed25519"), "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
    let key = shop.dir.join("id_ed25519").to_str().unwrap().to_owned();
    let file = |name: &str| fs::read_to_string(shop.dir.join(name)).unwrap_or_default();
    let make = |question: &str, more: &[&str]| {
        for name in ["calls", "answer", "sudo", "input"] {
            let _ = fs::remove_file(shop.dir.join(name));
        }
        fs::write(shop.dir.join("question"), question).unwrap();
        let args = [&["app-link", HOST, "--add-user", "anna-1"], more].concat();
        let mut app = App::program(&shop, &args);
        app.send(&json!({ "token": "", "secret": "74686520736563726574" }), b"");
        let mut head = String::new();
        app.output.read_line(&mut head).unwrap();
        app.end();
        // Without a token and without a question, there is only an error.
        serde_json::from_str::<Json>(&head).unwrap_or_default()
    };
    let of_key = format!("Enter passphrase for key '{key}': ");
    for (question, more) in [(of_key.as_str(), &[][..]), (&of_key, &["--ssh-key", &key]), ("", &[])]
    {
        let head = make(question, more);
        assert!(head["token"].is_null() && head["unknown"].is_null(), "{head}");
        assert_eq!(file("answer").trim(), if question.is_empty() { "" } else { "the secret" });
        assert_eq!((file("sudo"), file("input")), (String::new(), String::new()));
        assert!(!file("calls").contains("sudo -S"));
    }
    let head = make("anna@db.example.com's password: ", &[]);
    assert_eq!((head["token"].as_str(), file("sudo").as_str()), (Some("hnk_made"), "the secret\n"));
    assert!(!file("calls").contains("the secret"));
    // With a key, no question of the server gets an answer, and `ssh` lets none through.
    let head = make("Enter passphrase for key '/not/here': ", &["--ssh-key", &key]);
    assert!(!head["unknown"]["secret"].is_null() && file("answer").is_empty(), "{head}");
    assert!(file("calls").contains("KbdInteractiveAuthentication=no"));
}
