//! A database on another computer, with the real `honk` and its server, and the false `ssh` of the
//! tests of `honk`.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;
use std::sync::Mutex;

use super::*;
use crate::cloud::Place;
use crate::known::{Known, List};
use crate::label::{Label, Tint};
use crate::vault::Vault;
use crate::web_view::Programs;

#[path = "../../../honk-cli/tests/common/dir.rs"]
mod dir;
#[path = "../../../honk-cli/tests/common/shop.rs"]
pub mod shop;

#[path = "../../../honk-cli/tests/common/typed.rs"]
mod typed;

const PLACE: &str = "anna@db.example.com";

/// The program from the same build.
pub fn program() -> PathBuf {
    let tests = env::current_exe().unwrap();
    let program = tests.ancestors().map(|dir| dir.join("honk")).find(|path| path.is_file());
    program.expect("run `cargo build -p honk-cli` first, or test the whole workspace")
}

fn honk() -> Command {
    let mut command = Command::new(program());
    command.env_clear().env("HOME", env::temp_dir());
    command
}

pub struct Remote {
    /// Its folder has the files that the app writes.
    pub shop: Shop,
    pub far: shop::Shop,
    /// The same data in a file.
    same: Database,
}

impl Remote {
    /// The start page of an app, and a server with the demo shop.
    fn new(name: &str) -> Self {
        Self::with_options(name, &[])
    }

    /// The same with more options for the server.
    pub fn with_options(name: &str, more: &[&str]) -> Self {
        Self::start(name, more, |db| {
            demo::fill(db).unwrap();
        })
    }

    fn start(name: &str, more: &[&str], fill: impl Fn(&Database)) -> Self {
        let mut far = shop::Shop::empty(name);
        fill(&Database::create_with_history(far.dir.join("db")).unwrap());
        far.serve(more);
        let near = far.dir.join("near");
        fs::create_dir(&near).unwrap();
        let same = Database::create(near.join("same")).unwrap();
        fill(&same);
        let mut ui = harness(App::new(None), Theme::Light);
        // The app gives its own environment to the program.
        let honk = near.join("honk");
        let (here, program) = (far.dir.display(), program());
        let script = format!(
            "#!/bin/sh\nexport HERE={here} TMPDIR={here}/tmp PATH={here}/bin HOME={here}\nexec {} \"$@\"\n",
            program.display()
        );
        shop::program(&honk, &script);
        ui.state_mut().programs = Programs {
            honk,
            vault: Vault::File(near.join("credentials.json")),
            ..Programs::default()
        };
        ui.run_steps(30);
        Self { shop: Shop { dir: near, ui }, far, same }
    }

    pub fn token(&self, role: &str) -> String {
        fs::read_to_string(self.far.dir.join(role)).unwrap().trim().to_owned()
    }

    fn far_value(&self, query: &str) -> String {
        self.same.query(query, &QueryOptions::default()).unwrap().rows[0][0].to_string()
    }

    /// What another program does with the server.
    fn elsewhere(&self, path: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(&self.far.address).unwrap();
        let (host, token) = (&self.far.address, self.token("write"));
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nContent-Type: \
             application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        answer
    }

    /// Whether the server has a record like this.
    fn has_saved(&self, query: &str) -> bool {
        let body = serde_json::json!({ "query": query }).to_string();
        self.elsewhere("/v1/query", &body).contains("\"rows\":[[")
    }

    /// The field with exactly this name, or else the one that has it in its name.
    fn field<'a>(&'a self, label: &'a str) -> egui_kittest::Node<'a> {
        let ui = &self.shop.ui;
        ui.query_by_label(label).unwrap_or_else(|| ui.get_by_label_contains(label))
    }

    /// Whether the person sees all texts with these parts, up to their ends.
    pub fn all_in_window(&self, texts: &[&str]) {
        let window = self.shop.ui.ctx.content_rect();
        for text in texts {
            let nodes: Vec<_> = self.shop.ui.query_all_by_label_contains(text).collect();
            assert!(!nodes.is_empty(), "{text}");
            for node in nodes {
                assert!(window.contains_rect(node.rect()), "{text}: {:?}", node.rect());
            }
        }
    }

    pub fn change(&mut self, label: &str, text: &str) {
        self.field(label).focus();
        self.shop.ui.run_steps(2);
        self.shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.shop.ui.run_steps(2);
        self.field(label).type_text(text);
        self.shop.ui.run_steps(2);
    }

    pub fn write(&mut self, label: &str, text: &str) {
        let input = self.field(label);
        input.focus();
        self.shop.ui.run_steps(2);
        self.field(label).type_text(text);
        self.shop.ui.run_steps(2);
    }

    /// Lets the false `ssh` go on after it started. A saved connection first reads its token on another thread, and a
    /// later frame starts `ssh`, so the window draws during the wait.
    pub fn let_ssh_go(&mut self) {
        self.wait_for_ssh();
        self.far.connect();
    }

    pub fn wait_for_ssh(&mut self) {
        let start = Instant::now();
        while !self.far.dir.join("words").exists() {
            assert!(start.elapsed() < Duration::from_secs(20), "no ssh started");
            self.shop.ui.run_steps(1);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn says(&self, text: &str) -> bool {
        self.shop.ui.query_all_by_label_contains(text).next().is_some()
    }

    pub fn click(&mut self, label: &str) {
        self.shop.ui.get_by_label(label).click();
        self.shop.ui.run_steps(30);
    }

    pub fn wait(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.shop.has(text) {
            assert!(Instant::now() < end, "{text}");
            std::thread::sleep(Duration::from_millis(5));
            self.shop.ui.run_steps(2);
        }
        self.shop.ui.run_steps(30);
    }

    /// Fills the form and connects.
    fn ask(&mut self, token: &str) {
        self.click("Connect to a cloud database");
        self.with_ssh(PLACE);
        self.write("Token", token);
        self.click("Connect");
    }

    /// The way with `ssh`, with all fields. Most people need no token there.
    fn with_ssh(&mut self, place: &str) {
        self.click("SSH");
        assert!(!self.shop.has("Token"));
        self.write("SSH host", place);
        self.click("Advanced");
    }

    /// The way of a person who has a token.
    fn with_address(&mut self, host: &str, port: &str) {
        self.click("Address and token");
        self.write("Host", host);
        self.change("Port", port);
    }

    /// The app as after its next start, with the same list, vault and programs.
    pub fn restart(&mut self, file: &Path) {
        let programs = self.shop.ui.state().programs.clone();
        let list = List::at(file.to_owned());
        let programs = Programs { list: list.clone(), ..programs };
        self.shop.ui = harness(App::new(None).with_list(list), Theme::Light);
        self.shop.ui.state_mut().programs = programs;
        self.shop.ui.run_steps(5);
    }

    /// The end of the `ssh` from before, so that the test sees the next one.
    pub fn next_ssh(&self) {
        let _ = fs::remove_file(self.far.dir.join("words"));
    }

    pub fn connect(&mut self, role: &str) {
        self.ask(&self.token(role));
        self.let_ssh_go();
        self.wait("orders");
    }
}

#[test]
fn a_cloud_database_is_open_like_a_file() {
    let mut remote = Remote::new("app-read");
    remote.connect("read");
    remote.shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    let name = remote.far_value("customers | sort id | take 1 | select name");
    remote.wait(&name);
    assert!(remote.shop.has(PLACE));
    for only_for_a_file in ["Add record", "Import a file", "Open Web view", "New collection"] {
        assert!(!remote.shop.has(only_for_a_file), "{only_for_a_file}");
    }

    remote.shop.show("customers", 1);
    remote.wait(&remote.far_value("customers | where id = 1 | select email"));
    remote.shop.click("Charts");
    remote.wait("Open as a query");
    remote.shop.click("Plot");

    let query = "orders | group status | agg n = count() | sort -n";
    remote.shop.go(Action::Query(query.into()));
    let count =
        remote.far_value("orders | group status | agg n = count() | sort -n | select n | take 1");
    remote.wait(&count);

    remote.shop.go(Action::Export("orders | where status = \"paid\"".into()));
    let path = remote.shop.dir.join("paid.xlsx");
    let ctx = remote.shop.ui.ctx.clone();
    remote.shop.ui.state_mut().workspace().export_to(&ctx, path.clone());
    remote.wait("rows to paid.xlsx");
    let rows = honk_import::read_tabs(&path).unwrap()[0].source(1).unwrap().rows.len();
    let count = remote.far_value("orders | where status = \"paid\" | agg count()");
    assert_eq!(rows.to_string(), count);
    // The values and the zone go to the server apart from the query.
    remote.shop.start_query(values::DAYS, values::PARAMS, "Asia/Tokyo");
    remote.wait("2026-01-01 05:00");
    remote.shop.click("Export");
    let days = remote.shop.dir.join("days.xlsx");
    remote.shop.ui.state_mut().workspace().export_to(&ctx, days.clone());
    remote.wait("to days.xlsx");
    let file = values::cells(&days);
    assert!(file.contains("2026-01-01") && file.contains("| drop"), "{file}");
    // The file of another program stays, and a good export leaves only its own file.
    let part = remote.shop.dir.join("paid.xlsx.part");
    assert!(!part.exists());
    fs::write(&part, "of another program").unwrap();
    remote.shop.go(Action::Export("orders | where status = \"paid\"".into()));
    remote.shop.ui.state_mut().workspace().export_to(&ctx, path.clone());
    remote.wait("Cannot create");
    assert_eq!(fs::read_to_string(&part).unwrap(), "of another program");
    remote.shop.ui.state_mut().workspace().export = None;

    remote.shop.ui.state_mut().workspace().view = View::History;
    remote.wait("This token cannot read the history");
}

#[test]
fn a_query_means_the_same_in_a_cloud_database() {
    let mut remote = Remote::start("app-language", &[], language::fill);
    language::allow_all_signs(&remote.shop);
    remote.ask(&remote.token("read"));
    remote.let_ssh_go();
    remote.wait("things");
    language::check(&mut remote.shop);
}

#[test]
fn an_ended_connection_keeps_the_data_and_connects_again() {
    let mut remote = Remote::new("app-ends");
    remote.connect("write");
    remote.shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    let name = remote.far_value("customers | sort id | take 1 | select name");
    remote.wait(&name);
    remote.shop.ui.state_mut().workspace().view = View::History;
    remote.wait("change");

    rustix::process::kill_process(remote.far.ssh(), rustix::process::Signal::KILL).unwrap();
    remote.wait("There is no connection to anna@db.example.com now");
    remote.shop.ui.state_mut().workspace().view = View::Records;
    remote.wait(&name);
    remote.far.is_clean();

    // The token is saved, so nothing asks for it.
    remote.next_ssh();
    remote.click("Connect again");
    remote.let_ssh_go();
    remote.wait("orders");
}

#[test]
fn a_connection_that_does_not_open_says_why() {
    let mut remote = Remote::new("app-refused");
    remote.ask("not a token");
    remote.wait("This is not a token of honk serve.");
    assert!(!remote.far.dir.join("words").exists(), "no ssh started");
    remote.change("Token", "hnk_wrong");
    remote.click("Connect");
    remote.let_ssh_go();
    remote.wait("the token");
    remote.far.is_clean();
    assert!(!remote.shop.dir.join("credentials.json").exists(), "a wrong token is not saved");

    // Nobody answers, and the person does not want to wait.
    remote.next_ssh();
    let token = remote.token("read");
    remote.change("Token", &token);
    remote.click("Connect");
    remote.wait_for_ssh();
    remote.far.words();
    remote.wait("Sign in to the server with SSH");
    assert!(!remote.shop.has("SSH host"), "nothing to fill in now");
    remote.click("Cancel");
    remote.far.is_clean();
    // What the person wrote stays.
    remote.wait("Ready to connect");
    assert!(remote.shop.has_input(PLACE));
    remote.click("Cancel");
    remote.wait("Create a demo shop");
}

#[test]
fn a_cloud_database_stands_next_to_a_file_and_the_list_has_no_token() {
    let mut remote = Remote::new("app-both");
    let path = remote.shop.dir.join("bakery.honk");
    drop(Database::create_with_history(&path).unwrap());
    let file = remote.shop.dir.join("databases.json");
    let list = List::at(file.clone());
    list.add(&Known::File(path)).unwrap();
    let programs = remote.shop.ui.state().programs.clone();
    remote.shop.ui = harness(App::new(None).with_list(list), Theme::Light);
    remote.shop.ui.state_mut().programs = programs.clone();
    remote.shop.ui.run_steps(5);
    remote.click("Add a database");
    remote.connect("read");
    remote.shop.open_listed("bakery");
    assert!(remote.shop.has("Import a file"));
    // Its collections stay in the list, and a click goes back to it.
    remote.click("customers");
    let name = remote.far_value("customers | sort id | take 1 | select name");
    remote.wait(&name);
    assert!(!remote.shop.has("Import a file"));

    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains(PLACE) && !text.contains("hnk_"), "{text}");
    for role in ["read", "write"] {
        assert!(!text.contains(&remote.token(role)), "{text}");
    }
    // After the next start, one click opens it.
    remote.next_ssh();
    remote.restart(&file);
    remote.click(PLACE);
    remote.let_ssh_go();
    remote.wait("customers");
    assert!(!remote.shop.has("Token"));
}

/// One password for two people of a server on this computer. The first one is an admin.
#[test]
fn the_key_ring_opens_all_its_databases_with_one_password() {
    let mut remote = Remote::with_options("app-ring", &["--socket", "run"]);
    let here = format!("unix:{}", remote.far.dir.join("run").display());
    let setup = remote.far.finish(&["user", "setup", "db"]);
    let add = remote.far.finish(&["user", "add", "db", "bo", "--person", "--role", "read"]);
    for (name, invited, mut answers) in
        [("ada", setup, vec![typed::RING, typed::RING]), ("bo", add, vec![typed::RING])]
    {
        let invited = String::from_utf8(invited).unwrap();
        answers.push(invited.trim().lines().last().unwrap());
        let command =
            remote.far.command(&["login", "add", &here, "--computer", "a", "--name", name]);
        let joined = typed::typed(command, &answers, "");
        assert!(joined.status.success(), "{joined:?}");
    }
    let file = remote.shop.dir.join("databases.json");
    let programs = remote.shop.ui.state().programs.clone();
    remote.shop.ui = harness(App::new(None).with_list(List::at(file.clone())), Theme::Light);
    remote.shop.ui.state_mut().programs = programs.clone();
    remote.shop.ui.run_steps(5);

    remote.click("Connect to a cloud database");
    let (ada, bo) = (format!("{here}, as ada"), format!("{here}, as bo"));
    remote.wait(&bo);
    // The first field takes a paste, without a click.
    remote.click("SSH");
    remote.shop.ui.event(Event::Paste(PLACE.into()));
    remote.shop.ui.run_steps(2);
    assert!(remote.shop.has_input(PLACE));
    remote.click("Another way to connect");
    remote.click(&ada);
    remote.wait("Password of your key ring");
    remote.write("Password of your key ring", "not the password");
    remote.click("Unlock");
    remote.wait("The password of the key ring is wrong.");
    remote.write("Password of your key ring", typed::RING);
    remote.click("Unlock");
    remote.wait("orders");
    remote.shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    let name = remote.far_value("customers | sort id | take 1 | select name");
    remote.wait(&name);
    assert!(remote.shop.has("Add record"), "an admin writes here");

    // The second one asks for nothing.
    remote.click("Add a database");
    remote.click("Connect to a cloud database");
    remote.wait(&bo);
    remote.click(&bo);
    // The first database has the same collections, so only the list says when this one is open.
    let end = Instant::now() + Duration::from_secs(20);
    while !fs::read_to_string(&file).unwrap().contains("\"bo\"") && Instant::now() < end {
        remote.shop.ui.run_steps(2);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!remote.shop.has("Password of your key ring"));

    // The list has the names, and no secret. After the next start, the key ring is locked.
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"ada\"") && text.contains("\"bo\""), "{text}");
    assert!(!text.contains("hnk_") && !text.contains(typed::RING), "{text}");
    remote.shop.ui = harness(App::new(None).with_list(List::at(file)), Theme::Light);
    remote.shop.ui.state_mut().programs =
        Programs { ring: crate::ring::Ring::default(), ..programs };
    remote.shop.ui.run_steps(5);
    remote.click(&bo);
    remote.wait("Password of your key ring");
    remote.click("Cancel");
    assert!(remote.shop.has("Create a demo shop"));
}

#[test]
fn a_change_reaches_the_other_computer_and_never_replaces_another_one() {
    let mut remote = Remote::new("app-write");
    remote.connect("write");
    remote.shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    remote.shop.show("customers", 1);
    remote.wait("More for this record");
    assert!(!remote.shop.has("More for this collection"));
    remote.click("Edit");
    remote.change("name  (", "Ada of the app");
    remote.click("Save changes");
    remote.wait("Saved record 1 in customers");
    assert!(remote.has_saved("customers | where id = 1 and name = \"Ada of the app\" | select id"));

    // Somebody else changes the record while the form is open.
    remote.wait("Edit");
    remote.click("Edit");
    remote.elsewhere(
        "/v1/write",
        r#"{"changes":[{"op":"update","collection":"customers","id":"1","record":{"country":"Peru"}}]}"#,
    );
    remote.change("name  (", "Ada again");
    remote.click("Save changes");
    remote.wait("Nothing was saved: this record changed");
    remote.wait("Changed while you edited");
    assert!(!remote.has_saved("customers | where name = \"Ada again\" | select id"));
    remote.click("Save changes");
    remote.wait("Saved record 1 in customers");
    let both = "customers | where name = \"Ada again\" and country = \"Peru\" | select id";
    assert!(remote.has_saved(both));

    // The question names the computer. A record that is different now stays.
    remote.wait("More for this record");
    remote.click("More for this record");
    remote.click("Delete");
    remote.wait("Delete this record from the database on anna@db.example.com?");
    let unknown = "This record has a field that this version of the app does not know";
    assert!(!remote.shop.has(unknown));
    let db = remote.shop.ui.state_mut().workspace().db().clone();
    db.cloud().unwrap().add_unknown_field("customers");
    remote.wait(unknown);
    assert!(!remote.shop.has("Delete for ever"));
    remote.elsewhere(
        "/v1/write",
        r#"{"changes":[{"op":"update","collection":"customers","id":"1","record":{"country":"Chad"}}]}"#,
    );
    remote.click("Delete record");
    remote.wait("Nothing was deleted");
    remote.wait("Chad");

    remote.click("Close");
    remote.click("Add record");
    remote.change("name  (", "New here");
    remote.click("Save record");
    remote.wait("Saved record 5001 in customers");
    remote.wait("More for this record");
    remote.click("More for this record");
    remote.click("Delete");
    remote.click("Delete record");
    remote.wait("Deleted record 5001 from customers");
    assert!(!remote.has_saved("customers | where name = \"New here\" | select id"));
}

#[test]
fn a_change_without_an_answer_is_not_sent_again() {
    use rustix::process::{Signal, kill_process};
    let mut remote = Remote::new("app-unknown");
    remote.connect("write");
    remote.shop.show("customers", 1);
    remote.wait("More for this record");
    remote.click("Edit");
    remote.change("name  (", "Perhaps");
    kill_process(remote.far.server(), Signal::STOP).unwrap();
    remote.click("Save changes");
    remote.wait("Waiting for anna@db.example.com");
    assert!(remote.shop.ui.query_by_label("Save changes").is_none());
    kill_process(remote.far.ssh(), Signal::KILL).unwrap();
    remote.wait("nobody knows if this change was saved");
    kill_process(remote.far.server(), Signal::CONT).unwrap();
    // Without the record of now, there is no second try.
    assert!(remote.shop.ui.query_by_label("Save changes").is_none());
    remote.click("Load the record again");
    remote.wait("The record cannot be read now");
    assert!(remote.shop.ui.query_by_label("Save changes").is_none());
    assert!(remote.shop.has("Drop my edits and connect again"));
}

#[test]
fn the_form_gives_a_name_and_a_color_and_has_a_guide() {
    static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let mut remote = Remote::new("app-named");
    let file = remote.shop.dir.join("databases.json");
    let mut programs = remote.shop.ui.state().programs.clone();
    programs.browser = |page| {
        OPENED.lock().unwrap().push(page.to_owned());
        Ok(())
    };
    remote.shop.ui = harness(App::new(None).with_list(List::at(file.clone())), Theme::Light);
    remote.shop.ui.state_mut().programs = programs.clone();
    remote.shop.ui.run_steps(5);

    remote.click("Connect to a cloud database");
    // The keyboard reaches the sign, and only the address of the guide goes to the browser.
    let sign = "How to set this up. Opens the guide in your browser";
    remote.shop.ui.get_by_label(sign).focus();
    remote.shop.ui.run_steps(2);
    remote.shop.ui.key_down(Key::Enter);
    remote.shop.ui.step();
    remote.shop.ui.key_up(Key::Enter);
    let end = Instant::now() + Duration::from_secs(20);
    while OPENED.lock().unwrap().is_empty() {
        assert!(Instant::now() < end, "the guide opens in the browser");
        std::thread::sleep(Duration::from_millis(5));
        remote.shop.ui.run_steps(2);
    }
    let guide = Path::new("https://honkdb.com/docs/server#in-the-desktop-app");
    assert_eq!(*OPENED.lock().unwrap(), [guide]);

    remote.with_ssh(PLACE);
    remote.write("Token", &remote.token("write"));
    remote.write(NAME, "my website");
    remote.click("Red");
    remote.click("Connect");
    remote.let_ssh_go();
    remote.wait("orders");
    assert!(remote.shop.has("Database anna@db.example.com, my website, red"));
    // The question before a delete names the real computer, and not the name.
    remote.shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    remote.shop.show("orders", 7);
    remote.wait("More for this record");
    remote.click("More for this record");
    remote.click("Delete");
    remote.wait("Delete this record from the database on anna@db.example.com?");
    remote.click("Keep it");

    let (list, labels) = (
        fs::read_to_string(&file).unwrap(),
        fs::read_to_string(remote.shop.dir.join("labels.json")).unwrap(),
    );
    assert!(!list.contains("my website") && labels.contains("my website"), "{list}{labels}");
    assert!(!labels.contains("hnk_") && !labels.contains(&remote.token("write")), "{labels}");

    // After the next start, the form has them. A corrected address takes them along.
    remote.shop.ui = harness(App::new(None).with_list(List::at(file.clone())), Theme::Light);
    remote.shop.ui.state_mut().programs = programs;
    remote.shop.ui.run_steps(5);
    remote.click("More for my website");
    remote.click("Edit connection");
    remote.wait("Edit the connection");
    remote.click("Advanced");
    assert!(remote.shop.has_input("anna") && remote.shop.has_input("my website"));
    remote.next_ssh();
    remote.change("SSH user", "bob");
    remote.click("Connect");
    remote.let_ssh_go();
    remote.wait("orders");
    assert!(remote.shop.has("Database bob@db.example.com, my website, red"));
    let labels = fs::read_to_string(remote.shop.dir.join("labels.json")).unwrap();
    assert!(labels.contains("bob@") && !labels.contains("anna@"), "{labels}");
}

/// With the label of a test, a person could change the database of the live website.
#[test]
fn a_corrected_address_keeps_the_label_that_is_there() {
    let mut remote = Remote::new("app-label-kept");
    let file = remote.shop.dir.join("databases.json");
    let list = List::at(file.clone());
    let cloud = |host: &str| {
        Known::Cloud(Place { host: host.into(), port: 7600, cert: None, login: None, net: None })
    };
    let (live, test) = (cloud(PLACE), cloud("test.example.com"));
    let label = |name: &str, color| Label { name: name.into(), color: Some(color) };
    let (live_label, test_label) = (label("live", Tint::Red), label("test", Tint::Green));
    let programs = remote.shop.ui.state().programs.clone();
    // Without a change in the form the label of the live database stays. With one, the person decides.
    for new in [None, Some("new")] {
        for (known, label) in [(&live, &live_label), (&test, &test_label)] {
            list.add(known).unwrap();
            list.labels().save(known, label, || list.read()).unwrap();
        }
        remote.shop.ui = harness(App::new(None).with_list(List::at(file.clone())), Theme::Light);
        remote.shop.ui.state_mut().programs = programs.clone();
        remote.shop.ui.run_steps(5);
        // This one is from 0.4.0, which saved no token. So the app asks one last time.
        remote.click("test, green");
        remote.wait("Give it one last time");
        remote.change("SSH host", PLACE);
        if let Some(name) = new {
            remote.change("Name (shown", name);
        }
        remote.write("Token", &remote.token("read"));
        remote.click("Connect");
        remote.let_ssh_go();
        remote.wait("orders");
        let expected = new.map_or(live_label.clone(), |name| label(name, Tint::Green));
        let color = if new.is_some() { "green" } else { "red" };
        assert!(remote.shop.has(&format!("Database {PLACE}, {}, {color}", expected.name)));
        let labels = list.labels().read().unwrap();
        assert_eq!(labels.get(&live.key()), Some(&expected));
        assert_eq!(labels.len(), 1, "the old address left the list, and its label too");
        // The next round starts a new `ssh`.
        remote.shop.ui = harness(App::new(None), Theme::Light);
        remote.far.is_clean();
        fs::remove_file(remote.far.dir.join("words")).unwrap();
    }
}

/// What a person expects: write it one time, and then only open it.
#[test]
fn a_connection_is_saved_one_time_and_opens_after_a_restart() {
    let mut remote = Remote::new("app-saved");
    let file = remote.shop.dir.join("databases.json");
    let secrets = remote.shop.dir.join("credentials.json");
    remote.restart(&file);
    // Without `ssh`: the host, the port and the token.
    let (host, port) = remote.far.address.rsplit_once(':').unwrap();
    let (host, port) = (host.to_owned(), port.to_owned());
    remote.click("Connect to a cloud database");
    remote.with_address(&host, &port);
    remote.write("Token", &remote.token("read"));
    remote.click("Save");
    remote.wait("Saved. Select it in the list to open it.");
    for _ in 0..2 {
        remote.restart(&file);
        remote.click(&host);
        remote.wait("customers");
        assert!(!remote.shop.has("Token"));
    }
    assert!(!remote.far.dir.join("words").exists(), "no ssh");
    // The list of 0.4.0 has only what it can read.
    let list = |name: &str| fs::read_to_string(remote.shop.dir.join(name)).unwrap();
    assert!(!list("databases.json").contains(&host) && list("connections.json").contains(&host));
    assert!(!list("connections.json").contains("hnk_"));

    // Another token, with the rights to write.
    remote.click(&format!("More for {host}"));
    remote.click("Edit connection");
    remote.wait("Edit the connection");
    assert!(remote.shop.has_input(&host) && remote.shop.has_input(&port));
    remote.change("Token", &remote.token("admin"));
    remote.click("Connect");
    remote.wait("customers");
    remote.shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    remote.wait("Add record");

    // Without a saved token, the app asks each time.
    remote.click(&format!("More for {host}"));
    remote.click("Edit connection");
    remote.wait("Edit the connection");
    remote.click("Advanced");
    remote.click("Save the token and the password on this computer");
    remote.click("Connect");
    remote.wait("customers");
    assert!(!fs::read_to_string(&secrets).unwrap().contains(&host));
    remote.restart(&file);
    remote.click(&host);
    remote.wait("Give it one last time");
    remote.write("Token", &remote.token("read"));
    remote.click("Connect");
    remote.wait("customers");
    assert!(fs::read_to_string(&secrets).unwrap().contains(&host));

    // The saved token is only for its own server.
    remote.click(&format!("More for {host}"));
    remote.click("Edit connection");
    remote.wait("Edit the connection");
    remote.change("Host", "localhost");
    remote.click("Connect");
    remote.wait("do not go there");
    remote.click("Connect");
    remote.wait("Paste a token");
    remote.click("Cancel");

    // Its secrets go away with it.
    remote.click(&format!("More for {host}"));
    remote.click("Remove from the list");
    let end = Instant::now() + Duration::from_secs(20);
    while fs::read_to_string(&secrets).unwrap().contains(&host) {
        assert!(Instant::now() < end, "the token stays");
        std::thread::sleep(Duration::from_millis(5));
        remote.shop.ui.run_steps(2);
    }
    remote.restart(&file);
    assert!(!remote.shop.has(&host));
}

/// The certificate of `honk serve` can have any name. The person compares it one time.
#[test]
fn a_server_with_its_own_certificate_is_trusted_one_time() {
    let made = rcgen::generate_simple_self_signed(vec!["honkdb".into()]).unwrap();
    let dir = crate::test_dir::TestDir::new("app-cert");
    let write = |name: &str, text: String| {
        shop::private(&dir.join(name), text.as_bytes());
        dir.join(name).display().to_string()
    };
    let (cert, key) =
        (write("cert", made.cert.pem()), write("key", made.signing_key.serialize_pem()));
    let mut remote = Remote::with_options("app-trust", &["--tls-cert", &cert, "--tls-key", &key]);
    let file = remote.shop.dir.join("databases.json");
    remote.restart(&file);
    let (host, port) = remote.far.address.rsplit_once(':').unwrap();
    let (host, port) = (host.to_owned(), port.to_owned());
    remote.click("Connect to a cloud database");
    remote.with_address(&host, &port);
    remote.write("Token", &remote.token("read"));
    remote.click("Connect");
    remote.wait("Trust this server?");
    assert!(!remote.shop.dir.join("credentials.json").exists());
    remote.click("Trust and connect");
    remote.wait("customers");
    remote.restart(&file);
    remote.click(&host);
    remote.wait("customers");

    // Another certificate than before stops it, and the person decides again.
    let path = remote.shop.dir.join("connections.json");
    let text = fs::read_to_string(&path).unwrap();
    let at = text.find("\"proof\": \"").unwrap() + 10;
    let text = format!("{}{}{}", &text[..at], "0".repeat(64), &text[at + 64..]);
    fs::write(&path, text).unwrap();
    remote.restart(&file);
    remote.click(&host);
    remote.wait("The server has another certificate");
    remote.click("Cancel");

    // Through `ssh`, which proved the computer, nobody has to compare. 0.4.0 can still open this one.
    if !remote.shop.has("Connect to a cloud database") {
        remote.click("Add a database");
    }
    remote.ask(&remote.token("read"));
    remote.let_ssh_go();
    remote.wait("customers");
    let list = fs::read_to_string(&file).unwrap();
    assert!(list.contains(PLACE) && !list.contains("proof"), "{list}");
    assert!(fs::read_to_string(&path).unwrap().contains(PLACE));
    remote.next_ssh();
    remote.restart(&file);
    remote.click(PLACE);
    remote.let_ssh_go();
    remote.wait("customers");
}

/// `ssh` would ask the network for a computer with the name of the token, and a name goes to a file.
#[test]
fn a_token_in_the_wrong_field_goes_nowhere() {
    let mut remote = Remote::new("app-token-field");
    let file = remote.shop.dir.join("databases.json");
    let programs = remote.shop.ui.state().programs.clone();
    remote.shop.ui = harness(App::new(None).with_list(List::at(file)), Theme::Light);
    remote.shop.ui.state_mut().programs = programs;
    remote.shop.ui.run_steps(5);
    let token = remote.token("read");
    assert!(token.starts_with("hnk_"));

    remote.click("Connect to a cloud database");
    remote.click("Address and token");
    remote.write("Token", &token);
    remote.click("Another way to connect");
    remote.click("SSH");
    for place in [token.clone(), format!("anna@{token}"), format!("ssh://{token}/")] {
        remote.change("SSH host", &place);
        remote.click("Connect");
        assert!(remote.says("The text of the host is a token"));
    }
    remote.change("SSH host", PLACE);
    // The app showed all fields, because the wrong one can be there.
    remote.change("Name (shown", &token);
    remote.click("Connect");
    assert!(remote.says("The name is a token"));
    assert!(!remote.far.dir.join("words").exists(), "no ssh started");

    // The token is still in its own field, so the person corrects only the name.
    remote.change("Name (shown", "my website");
    remote.click("Connect");
    remote.let_ssh_go();
    remote.wait("orders");
    remote.click("More for my website");
    remote.click("Name and color");
    remote.change("Name (shown", &token);
    remote.click("Save");
    assert!(remote.says("The name is a token"));
    remote.click("Cancel");
    let labels = fs::read_to_string(remote.shop.dir.join("labels.json")).unwrap();
    assert!(labels.contains("my website") && !labels.contains("hnk_"), "{labels}");
}

/// A server without the package cannot make a token. The form then has the field for one.
#[cfg(unix)]
#[test]
fn a_server_that_makes_no_token_asks_for_one() {
    let mut remote = Remote::new("app-no-token");
    let honk = remote.shop.dir.join("false-honk");
    let advice = crate::connections::access::advice("sudo: unknown user honkdb").unwrap();
    shop::program(&honk, &format!("#!/bin/sh\necho 'honk: {advice}' >&2\nexit 1\n"));
    remote.shop.ui.state_mut().programs.honk = honk;
    remote.click("Connect to a cloud database");
    remote.click("SSH");
    remote.write("SSH host", PLACE);
    remote.click("Connect");
    remote.wait("The app cannot make a token on this server.");
    assert!(!remote.shop.has("hnk_"));
    remote.click("Enter a token");
    remote.shop.ui.run_steps(10);
    let token = remote.shop.ui.get_by_role_and_label(Role::PasswordInput, "Token");
    assert!(token.is_focused());
}

/// Writes the pictures of a connected app into `target/screenshots`.
#[test]
#[ignore = "it writes pictures"]
fn take_remote_screenshots() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
    fs::create_dir_all(&folder).unwrap();
    let mut remote = Remote::new("app-picture");
    remote.click("Connect to a cloud database");
    remote.with_ssh(PLACE);
    remote.write("Token", &remote.token("write"));
    remote.write(NAME, "my website");
    remote.click("Green");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-connect.png"));
    remote.click("Connect");
    remote.let_ssh_go();
    remote.wait("orders");
    let filter = "total > 100".into();
    remote.shop.go(Action::Browse { collection: "orders".into(), filter });
    remote.shop.show("orders", 7);
    remote.wait("paid");
    remote.click("More for my website");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-menu.png"));
    remote.click("Name and color");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-label.png"));
    remote.click("Cancel");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-records.png"));
    remote.shop.go(Action::Query("orders | group status | agg n = count() | sort -n".into()));
    remote.wait("shipped");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-query.png"));
    remote.shop.ui.state_mut().workspace().view = View::Charts;
    remote.shop.settle();
    remote.wait("Open as a query");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-charts.png"));
    remote.click("More for this record");
    remote.click("Delete");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-delete.png"));
    remote.click("Keep it");
    remote.click("Edit");
    remote.change("note  (", "Call before the delivery");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-edit.png"));
}
