//! The admin panel, with a small program in the place of `lobster`.

use std::fs;
use std::io;

use super::*;
use crate::panel::{Panel, Programs};

fn browser(page: &Path) -> io::Result<()> {
    assert_eq!(page, Path::new("/run/panel/open.html"));
    Ok(())
}

fn no_browser(_: &Path) -> io::Result<()> {
    Err(io::Error::other("there is none"))
}

fn shop(name: &str, browser: fn(&Path) -> io::Result<()>) -> Shop {
    let mut shop = Shop::new(name);
    let lobster = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/panel.sh");
    shop.ui.state_mut().programs = Programs { lobster, browser };
    shop
}

impl Shop {
    fn wait(&mut self, what: &str, is_there: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_there(self.ui.state()) {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
            self.ui.run_steps(2);
        }
        self.ui.run_steps(30);
    }

    fn open_panel(&mut self) {
        self.ui.get_by_label("Open admin panel").click();
        self.wait("the panel starts", |app| app.panel().is_some_and(Panel::is_ready));
    }
}

#[test]
fn the_panel_has_the_file_until_stop() {
    let mut shop = shop("panel", browser);
    shop.open_panel();
    assert!(shop.has("The admin panel is open"));
    assert_eq!(fs::read_to_string(shop.dir.join("arguments")).unwrap(), "panel --app\n");
    // The app does not have the file now.
    drop(Database::open(shop.dir.join("shop.lobster")).unwrap());
    // The password goes only to the clipboard.
    assert!(!shop.has("pass-word"));
    shop.ui.get_by_label("Copy password").click();
    shop.ui.step();
    let commands = &shop.ui.output().platform_output.commands;
    let copied = eframe::egui::OutputCommand::CopyText("pass-word".into());
    assert!(commands.contains(&copied));
    assert!(!shop.dir.join("stopped").exists());

    shop.ui.get_by_label("Stop").click();
    shop.wait("the database opens again", App::is_open);
    shop.settle();
    assert!(shop.dir.join("stopped").exists());
}

#[test]
fn a_panel_without_a_page_says_what_to_do() {
    let mut shop = shop("panel-page", no_browser);
    shop.open_panel();
    assert!(shop.has("Cannot open the browser: there is none."));
    assert!(shop.has("go to http://a1.localhost:4000/ and sign in as panel"));
    assert!(!shop.has("pass-word"));
}

#[test]
fn a_panel_that_does_not_start_gives_the_database_back() {
    let mut shop = shop("panel-error", browser);
    fs::write(shop.dir.join("answer"), "{\"ok\":false,\"error\":\"There is no free port.\"}\n")
        .unwrap();
    shop.open_panel();
    assert!(shop.has("The admin panel did not start") && shop.has("There is no free port."));
    shop.ui.get_by_label("Back to the database").click();
    shop.wait("the database opens again", App::is_open);
}

#[test]
fn an_edit_stops_the_panel() {
    let mut shop = shop("panel-edit", browser);
    shop.click("Add a record");
    shop.click("Open admin panel");
    assert!(shop.ui.state().is_open() && shop.has("Save or discard these changes first."));
}
#[test]
fn a_panel_that_ends_gives_the_database_back() {
    let mut shop = shop("panel-end", browser);
    let access = r#""link":"http://a1.localhost:4000/","name":"panel","password":"pass-word""#;
    let answer = format!(r#"{{"ok":true,"start":"/run/panel/open.html",{access}}}"#);
    fs::write(shop.dir.join("answer"), answer + "\n").unwrap();
    shop.ui.get_by_label("Open admin panel").click();
    shop.ui.run_steps(2);
    shop.wait("the database opens again", App::is_open);
    assert!(shop.has("The admin panel stopped"));
}
