//! The Web view, with a small program in the place of `honk`.

use std::fs;
use std::io;

use super::*;
use crate::web_view::{Programs, WebView};

fn browser(page: &Path) -> io::Result<()> {
    assert_eq!(page, Path::new("/run/web-view/open.html"));
    Ok(())
}

fn no_browser(_: &Path) -> io::Result<()> {
    Err(io::Error::other("there is none"))
}

fn shop(name: &str, browser: fn(&Path) -> io::Result<()>) -> Shop {
    let mut shop = Shop::new(name);
    let honk = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/web-view.sh");
    shop.ui.state_mut().programs = Programs { honk, browser, ..Programs::default() };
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

    fn open_web_view(&mut self) {
        self.ui.get_by_label("Open Web view").click();
        self.wait("the Web view starts", |app| app.web_view().is_some_and(WebView::is_ready));
    }
}

#[test]
fn the_web_view_has_the_file_until_stop() {
    let mut shop = shop("web-view", browser);
    shop.open_web_view();
    assert!(shop.has("The Web view is open"));
    assert_eq!(fs::read_to_string(shop.dir.join("arguments")).unwrap(), "web-view --app\n");
    // The app does not have the file now.
    drop(Database::open(shop.dir.join("shop.honk")).unwrap());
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
fn the_start_page_opens_in_the_browser_without_a_command() {
    let mut shop = shop("web-view-home", browser);
    let programs = shop.ui.state().programs.clone();
    shop.ui = harness(App::new(None), Theme::Light);
    shop.ui.state_mut().programs = programs;
    shop.ui.run_steps(5);
    shop.ui.get_by_label_contains("Use HonkDB in the browser").click();
    let end = Instant::now() + Duration::from_secs(20);
    while !shop.has("Your saved connections are open in the browser") {
        assert!(Instant::now() < end, "the page opens");
        std::thread::sleep(Duration::from_millis(5));
        shop.ui.run_steps(2);
    }
}

#[test]
fn a_web_view_without_a_page_says_what_to_do() {
    let mut shop = shop("web-view-page", no_browser);
    shop.open_web_view();
    assert!(shop.has("Cannot open the browser: there is none."));
    assert!(shop.has("go to http://a1.localhost:4000/ and sign in as web-view"));
    assert!(!shop.has("pass-word"));
}

#[test]
fn a_web_view_that_does_not_start_gives_the_database_back() {
    let mut shop = shop("web-view-error", browser);
    fs::write(shop.dir.join("answer"), "{\"ok\":false,\"error\":\"There is no free port.\"}\n")
        .unwrap();
    shop.open_web_view();
    assert!(shop.has("The Web view did not start") && shop.has("There is no free port."));
    shop.ui.get_by_label("Back to the database").click();
    shop.wait("the database opens again", App::is_open);
}

#[test]
fn an_edit_stops_the_web_view() {
    let mut shop = shop("web-view-edit", browser);
    shop.click("Add record");
    shop.click("Open Web view");
    assert!(shop.ui.state().is_open());
    // The form of a new record can be longer than the window.
    let reason = shop.ui.get_by_label("Save or discard these changes first.").rect();
    assert!(reason.bottom() < shop.ui.get_by_label("Save record").rect().top().min(300.0));
}
#[test]
fn a_web_view_that_ends_gives_the_database_back() {
    let mut shop = shop("web-view-end", browser);
    let access = r#""link":"http://a1.localhost:4000/","name":"web-view","password":"pass-word""#;
    let answer = format!(r#"{{"ok":true,"start":"/run/web-view/open.html",{access}}}"#);
    fs::write(shop.dir.join("answer"), answer + "\n").unwrap();
    shop.ui.get_by_label("Open Web view").click();
    shop.ui.run_steps(2);
    shop.wait("the database opens again", App::is_open);
    assert!(shop.has("The Web view stopped"));
}
