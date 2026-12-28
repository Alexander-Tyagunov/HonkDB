//! Tests of work that ends with an internal fault. Its window must say so, and a person must be able to
//! close it. The fault comes after the last step, so a change is saved and the app does not know it.

use eframe::egui::Ui;

use super::*;
use crate::start::Start;
use crate::task::tests::set_fault;
use crate::task::{CHANGE_FAULT, FILE_FAULT};
use crate::web_view::Programs;

impl Shop {
    fn fault(&mut self, is_on: bool) {
        set_fault(&self.ui.ctx, is_on);
    }

    /// Clicks a button whose work ends with a fault, and closes the dialog, which says it.
    fn click_with_fault(&mut self, button: &str) {
        self.fault(true);
        self.click(button);
        self.fault(false);
        assert!(self.has(CHANGE_FAULT), "{button}");
        self.click("Cancel");
        assert!(!self.has(CHANGE_FAULT), "{button}");
    }

    fn database(&mut self) -> Database {
        self.ui.state_mut().workspace().database().clone()
    }
}

#[test]
fn each_dialog_that_changes_the_database_says_a_fault_and_closes() {
    let mut shop = Shop::new("faults");
    shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });

    shop.more("Rename");
    shop.write("New name", "clients");
    shop.click("Continue");
    shop.click_with_fault("Save the new name");
    // It was saved, so the app must not say that nothing changed.
    assert!(shop.database().read().unwrap().catalog().collection("clients").is_ok());

    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.more("Rules");
    shop.click_with_fault("Save rules");

    shop.more("Faster searches");
    shop.fault(true);
    shop.click("Index note");
    shop.fault(false);
    assert!(shop.has(CHANGE_FAULT));
    shop.ui.key_press(Key::Escape);
    shop.settle();
    assert!(!shop.has(CHANGE_FAULT));

    shop.click("History");
    shop.click("Delete the history");
    shop.click("I know that nobody can undo this");
    shop.click_with_fault("Delete the history for ever");
    assert!(shop.database().read().unwrap().catalog().history.is_none());
}

#[test]
fn a_look_at_a_change_says_a_fault_and_can_run_again() {
    let mut shop = Shop::new("fault-look");
    shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    shop.more("Rename");
    shop.write("New name", "clients");
    shop.fault(true);
    shop.click("Continue");
    // Nothing was going to be saved, so this has another text.
    assert!(shop.has("An internal fault stopped this work.") && !shop.has(CHANGE_FAULT));
    shop.fault(false);
    shop.click("Continue");
    assert!(shop.has("Nothing is saved yet"));
}

#[test]
fn an_import_and_an_export_say_a_fault() {
    let mut shop = Shop::new("fault-files");
    let file = shop.dir.join("towns.csv");
    std::fs::write(&file, "name\nBonn\nOslo\n").unwrap();
    shop.import(file);
    shop.fault(true);
    shop.click("Import 2 records");
    shop.fault(false);
    assert!(shop.has(CHANGE_FAULT));
    assert_eq!(shop.value("towns | agg count()"), "2");

    shop.go(Action::Export("orders".into()));
    let (ctx, path) = (shop.ui.ctx.clone(), shop.dir.join("orders.csv"));
    shop.fault(true);
    shop.ui.state_mut().workspace().export_to(&ctx, path);
    shop.settle();
    shop.fault(false);
    assert!(shop.has(FILE_FAULT));
    shop.click("Cancel");
    assert!(shop.ui.state_mut().workspace().export.is_none());
}

#[test]
fn the_pages_say_a_fault() {
    let mut shop = Shop::new("fault-pages");
    shop.fault(true);
    shop.go(Action::Query("orders | take 3".into()));
    assert!(shop.has("An internal fault stopped this work."));
    shop.fault(false);
    shop.click("Run query");
    assert!(!shop.has("An internal fault"));

    shop.fault(true);
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    assert!(shop.has("An internal fault stopped this work."));
    shop.click("Charts");
    assert!(shop.has("An internal fault stopped this work."));
}

#[test]
fn the_start_page_says_a_fault() {
    let shop = Shop::new("fault-start");
    let path = shop.dir.join("other.honk");
    Database::create(&path).unwrap();
    let mut is_asked = false;
    let show = move |ui: &mut Ui, start: &mut Start| {
        if !std::mem::replace(&mut is_asked, true) {
            theme::install(ui.ctx());
            set_fault(ui.ctx(), true);
            *start = Start::of_file(ui, path.clone());
        }
        assert!(start.show(ui, &Programs::default()).is_none());
    };
    let mut ui =
        Harness::builder().with_size(vec2(1280.0, 820.0)).build_ui_state(show, Start::default());
    let end = Instant::now() + Duration::from_secs(20);
    while ui.query_by_label_contains("An internal fault stopped this work").is_none() {
        assert!(Instant::now() < end, "no text about the fault");
        ui.run_steps(2);
        std::thread::sleep(Duration::from_millis(5));
    }
}
