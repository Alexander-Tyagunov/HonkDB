//! A database on another computer, with the real `lobster` and its server, and the false `ssh` of the
//! tests of `lobster`.

use std::env;
use std::fs;
use std::process::Command;

use super::*;
use crate::panel::Programs;

#[path = "../../../lobster-cli/tests/common/dir.rs"]
mod dir;
#[path = "../../../lobster-cli/tests/common/shop.rs"]
mod shop;

const PLACE: &str = "anna@db.example.com";

/// The program from the same build.
fn program() -> PathBuf {
    let tests = env::current_exe().unwrap();
    let program = tests.ancestors().map(|dir| dir.join("lobster")).find(|path| path.is_file());
    program.expect("run `cargo build -p lobster-cli` first, or test the whole workspace")
}

fn lobster() -> Command {
    let mut command = Command::new(program());
    command.env_clear().env("HOME", env::temp_dir());
    command
}

struct Remote {
    /// Its folder has the files that the app writes.
    shop: Shop,
    far: shop::Shop,
    /// The same data in a file.
    same: Database,
}

impl Remote {
    /// The start page of an app, and a server with the demo shop.
    fn new(name: &str) -> Self {
        let mut far = shop::Shop::empty(name);
        demo::fill(&Database::create_with_history(far.dir.join("db")).unwrap()).unwrap();
        far.serve(&[]);
        let near = far.dir.join("near");
        fs::create_dir(&near).unwrap();
        let same = Database::create(near.join("same")).unwrap();
        demo::fill(&same).unwrap();
        let mut ui = harness(App::new(None), Theme::Light);
        // The app gives its own environment to the program.
        let lobster = near.join("lobster");
        let (here, program) = (far.dir.display(), program());
        let script = format!(
            "#!/bin/sh\nexport HERE={here} TMPDIR={here}/tmp PATH={here}/bin\nexec {} \"$@\"\n",
            program.display()
        );
        shop::program(&lobster, &script);
        ui.state_mut().programs = Programs { lobster, ..Programs::default() };
        ui.run_steps(30);
        Self { shop: Shop { dir: near, ui }, far, same }
    }

    fn token(&self, role: &str) -> String {
        fs::read_to_string(self.far.dir.join(role)).unwrap().trim().to_owned()
    }

    fn far_value(&self, query: &str) -> String {
        self.same.query(query, &QueryOptions::default()).unwrap().rows[0][0].to_string()
    }

    fn write(&mut self, label: &str, text: &str) {
        let input = self.shop.ui.get_by_label_contains(label);
        input.focus();
        self.shop.ui.run_steps(2);
        self.shop.ui.get_by_label_contains(label).type_text(text);
        self.shop.ui.run_steps(2);
    }

    fn click(&mut self, label: &str) {
        self.shop.ui.get_by_label(label).click();
        self.shop.ui.run_steps(30);
    }

    fn wait(&mut self, text: &str) {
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
        self.write("Computer", PLACE);
        self.write("Token", token);
        self.click("Connect");
    }

    fn connect(&mut self, role: &str) {
        self.ask(&self.token(role));
        self.far.connect();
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
    for only_for_a_file in ["Add record", "Import a file", "Admin panel", "New collection"] {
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
    let rows = lobster_import::read_tabs(&path).unwrap()[0].source(1).unwrap().rows.len();
    let count = remote.far_value("orders | where status = \"paid\" | agg count()");
    assert_eq!(rows.to_string(), count);

    remote.shop.ui.state_mut().workspace().view = View::History;
    remote.wait("This token cannot read the history");
}

#[test]
fn an_ended_connection_keeps_the_data_and_asks_for_the_token_again() {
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

    remote.click("Connect again");
    assert!(remote.shop.has_input(PLACE));
    let token = remote.token("write");
    assert!(!remote.shop.has_input(&token));
    fs::remove_file(remote.far.dir.join("words")).unwrap();
    remote.write("Token", &token);
    remote.click("Connect");
    remote.far.connect();
    remote.wait("orders");
}

#[test]
fn a_connection_that_does_not_open_says_why() {
    let mut remote = Remote::new("app-refused");
    remote.ask("not a token");
    remote.far.connect();
    remote.wait("This is not a token of lobster serve.");
    remote.far.is_clean();

    // An admin token can change the server, so it does not belong in a window with data.
    fs::remove_file(remote.far.dir.join("words")).unwrap();
    let token = remote.token("admin");
    remote.write("Token", &token);
    remote.click("Connect");
    remote.far.connect();
    remote.wait("admin");
    assert!(!remote.shop.has(&token));

    // Nobody answers, and the person does not want to wait.
    fs::remove_file(remote.far.dir.join("words")).unwrap();
    let token = remote.token("read");
    remote.write("Token", &token);
    remote.click("Connect");
    remote.far.words();
    remote.click("Cancel");
    remote.far.is_clean();
    remote.wait("Create a demo shop");
}

/// Writes the pictures of a connected app into `target/screenshots`.
#[test]
#[ignore = "it writes pictures"]
fn take_remote_screenshots() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
    fs::create_dir_all(&folder).unwrap();
    let mut remote = Remote::new("app-picture");
    remote.click("Connect to a cloud database");
    remote.write("Computer", PLACE);
    picture(&mut remote.shop.ui, false, &folder.join("cloud-connect.png"));
    remote.click("Cancel");
    remote.connect("read");
    let filter = "total > 100".into();
    remote.shop.go(Action::Browse { collection: "orders".into(), filter });
    remote.shop.show("orders", 7);
    remote.wait("paid");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-records.png"));
    remote.shop.go(Action::Query("orders | group status | agg n = count() | sort -n".into()));
    remote.wait("shipped");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-query.png"));
    remote.shop.ui.state_mut().workspace().view = View::Charts;
    remote.shop.settle();
    remote.wait("Open as a query");
    picture(&mut remote.shop.ui, false, &folder.join("cloud-charts.png"));
}
