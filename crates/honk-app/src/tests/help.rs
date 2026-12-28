//! Help: a person reads the documents, opens what an agent cites, and runs an example.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui::{Key, OpenUrl};
use egui_kittest::kittest::Queryable;
use honk_docs::DOCS;

use super::Shop;
use crate::app::Action;
use crate::workspace::View;

const SECTION: &str = "query-guide#follow-a-link";

impl Shop {
    fn here(&mut self) -> String {
        self.ui.state_mut().workspace().help.as_ref().unwrap().here().to_owned()
    }

    pub fn look_for(&mut self, text: &str) {
        let input = self.ui.get_by_label("Search the help");
        input.focus();
        self.ui.run_steps(2);
        self.ui.get_by_label("Search the help").type_text(text);
        self.settle();
    }
}

#[test]
fn a_person_opens_the_section_that_an_agent_cites() {
    let mut shop = Shop::new("help-cite");
    shop.click("Help");
    assert_eq!(shop.here(), "start");
    let link = "https://localhost:7700/#help/query-guide%23follow-a-link";
    for target in [SECTION, link] {
        shop.look_for(&DOCS.citation("Learn HonkQuery > Follow a link", target));
        assert!(shop.has("The section of this citation"));
        shop.ui.key_press(Key::Enter);
        shop.settle();
        assert_eq!(shop.here(), SECTION);
        assert!(shop.has("There are no joins"));
        // The section is at the top of the page.
        let place = shop.ui.get_by_label("Copy the citation of query-guide#follow-a-link").rect();
        assert!((40.0..160.0).contains(&place.top()), "{place:?}");
        shop.look_for("limits");
        shop.ui.key_press(Key::Enter);
        shop.settle();
        assert_ne!(shop.here(), SECTION);
    }
}

#[test]
fn a_search_finds_sections_and_says_when_there_is_none() {
    let mut shop = Shop::new("help-search");
    shop.click("Help");
    shop.look_for("find missing values");
    shop.click("Learn HonkQuery > Find records > Find missing values");
    assert_eq!(shop.here(), "query-guide#find-missing-values");
    shop.look_for("zzzzqqqq");
    assert!(shop.has("No section has these words."));
    shop.ui.key_press(Key::Enter);
    shop.settle();
    assert_eq!(shop.here(), "query-guide#find-missing-values");
}

#[test]
fn an_example_runs_on_the_data_and_an_error_leads_to_the_mistakes() {
    let mut shop = Shop::new("help-run");
    shop.click("Ask a query");
    shop.click("Learn HonkQuery");
    assert_eq!(shop.here(), "query-guide");
    shop.look_for(SECTION);
    shop.ui.key_press(Key::Enter);
    shop.settle();
    let is_visible = |top: f32| (100.0..700.0).contains(&top);
    shop.ui
        .get_all_by_label("Run this query on your data")
        .find(|run| is_visible(run.rect().top()))
        .unwrap()
        .click();
    shop.settle();
    assert_eq!(shop.ui.state_mut().workspace().view, View::Query);
    let text = shop.ui.state_mut().workspace().query.text().to_owned();
    assert!(text.starts_with("orders | where customer.country"), "{text}");
    let ctx = shop.ui.ctx.clone();
    let action = Action::Query("orders | where totl > 1".into());
    shop.ui.state_mut().workspace().go(&ctx, action);
    shop.settle();
    shop.click("Common mistakes");
    assert_eq!(shop.here(), "query-mistakes");
}

#[test]
fn each_page_of_the_help_can_be_shown() {
    let mut shop = Shop::new("help-pages");
    shop.click("Help");
    for page in &DOCS.pages {
        shop.ui.state_mut().workspace().help.as_mut().unwrap().open(&page.page);
        shop.ui.run_steps(3);
        let first = DOCS.find(&page.page).unwrap();
        let name = first.title.split(" > ").last().unwrap();
        assert!(shop.has(name), "{}", page.page);
    }
    if let Some(folder) = std::env::var_os("SHOTS") {
        for address in ["start", SECTION, "query-mistakes", "limits", "web"] {
            shop.ui.state_mut().workspace().help.as_mut().unwrap().open(address);
            shop.ui.run_steps(30);
            let name = format!("app-{}.png", address.replace('#', "-"));
            let folder = Path::new(&folder);
            shop.ui.render().unwrap().save(folder.join(name)).unwrap();
        }
    }
    // An unknown address changes nothing.
    let before = shop.here();
    shop.ui.state_mut().workspace().help.as_mut().unwrap().open("nothing#here");
    assert_eq!(shop.here(), before);
}

#[test]
fn a_link_to_the_web_opens_in_the_browser() {
    static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let mut shop = Shop::new("help-web-link");
    shop.ui.state_mut().programs.browser = |page| {
        OPENED.lock().unwrap().push(page.to_owned());
        Err(io::Error::other("there is none"))
    };
    shop.go(Action::Help("start#install"));
    shop.click("Rust");
    let end = Instant::now() + Duration::from_secs(20);
    while !shop.has("Cannot open the browser: there is none.") {
        assert!(Instant::now() < end, "the app says why no page opens");
        std::thread::sleep(Duration::from_millis(5));
        shop.ui.run_steps(2);
    }
    assert_eq!(*OPENED.lock().unwrap(), [Path::new("https://rustup.rs")]);

    // Another kind of link could start a program.
    shop.ui.ctx.open_url(OpenUrl::same_tab("file:///etc/hosts"));
    shop.settle();
    assert_eq!(OPENED.lock().unwrap().len(), 1);
}
