//! The names and colors of the databases in the window.

use super::databases::two;
use super::*;
use crate::known::List;

impl Shop {
    fn labels(&self) -> String {
        std::fs::read_to_string(self.dir.join("app/labels.json")).unwrap_or_default()
    }

    /// Gives a name and a color in the dialog.
    fn label(&mut self, database: &str, name: &str, color: &str) {
        self.step(&format!("More for {database}"));
        self.step("Name and color");
        self.ui
            .get_by_role_and_label(Role::TextInput, "Name, optional. Only this app shows it")
            .focus();
        self.ui.run_steps(2);
        self.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.ui.key_press(Key::Backspace);
        self.ui.run_steps(2);
        self.ui
            .get_by_role_and_label(Role::TextInput, "Name, optional. Only this app shows it")
            .type_text(name);
        self.ui.run_steps(2);
        self.ui.get_by_role_and_label(Role::RadioButton, color).click();
        self.ui.run_steps(30);
    }

    fn restart(&mut self) {
        let list = List::at(self.dir.join("app/databases.json"));
        self.ui = harness(App::new(None).with_list(list), Theme::Light);
        self.ui.run_steps(30);
    }
}

#[test]
fn a_database_has_the_name_and_the_color_of_the_person() {
    let mut shop = two("label");
    let before = shop.list();
    shop.label("blog", " my website ", "Green");
    let path = shop.path("blog").display().to_string();
    assert!(shop.has(&path), "the dialog shows the real place");
    shop.step("Save");
    assert!(shop.has("my website, green") && !shop.has("blog") && shop.has("bakery"));
    assert_eq!(shop.list(), before, "an app of version 0.4.0 can still read the list");

    // The real name stays at the top while the database is open.
    shop.restart();
    shop.open_listed("my website, green");
    assert!(shop.has("Database blog.honk, my website, green"));
    shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
    shop.ui.run_steps(30);
    shop.step("Go to the database bakery");
    shop.wait_until_open();
    assert!(shop.has("Database bakery.honk"));
    shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
    shop.ui.run_steps(30);
    shop.step(&format!("Go to the database my website ({path})"));

    // Escape changes nothing, and an empty name brings the real one back.
    shop.label("my website", "other", "Red");
    shop.ui.key_press(Key::Escape);
    shop.ui.run_steps(30);
    assert!(shop.has("my website, green") && !shop.has("Name and color"));
    shop.label("my website", "", "No color");
    shop.ui
        .get_by_role_and_label(Role::TextInput, "Name, optional. Only this app shows it")
        .focus();
    shop.ui.run_steps(2);
    shop.ui.key_press(Key::Enter);
    shop.ui.run_steps(30);
    assert!(shop.has("blog") && shop.has("Database blog.honk"));
    assert!(!shop.labels().contains("blog"), "{}", shop.labels());
}

#[test]
fn a_wrong_name_does_not_hide_which_database_it_is() {
    let mut shop = two("label-wrong");
    shop.label("blog", "bakery", "Red");
    shop.step("Save");
    // Both have the same name now, so each has its place too.
    let path = shop.path("blog").display().to_string();
    assert!(shop.has(&format!("bakery, {path}, red")));
    assert!(shop.ui.query_by_label("bakery").is_none());

    // A database that left the list comes back without the label.
    shop.step(&format!("More for bakery, {path}"));
    shop.step("Remove from the list");
    assert!(shop.has("bakery") && !shop.labels().contains("blog"));
    let path = shop.path("blog");
    shop.drop_file(path);
    assert!(shop.has("blog"));
}

#[test]
fn damaged_labels_do_not_stop_the_databases() {
    let mut shop = two("label-damaged");
    std::fs::write(shop.dir.join("app/labels.json"), "{").unwrap();
    shop.restart();
    assert!(shop.has("blog") && shop.has("bakery"));
    assert!(shop.ui.query_by_label_contains("cannot read the names and colors").is_some());
    shop.open_listed("blog");
    assert_eq!(shop.labels(), "{");
}
