//! The names and colors of the databases in the window.

use super::databases::two;
use super::*;
use crate::known::List;
use egui_kittest::kittest::NodeT;

impl Shop {
    fn labels(&self) -> String {
        std::fs::read_to_string(self.dir.join("app/labels.json")).unwrap_or_default()
    }

    /// Gives a name and a color in the dialog.
    fn label(&mut self, database: &str, name: &str, color: &str) {
        self.step(&format!("More for {database}"));
        self.step("Name and color");
        self.ui.get_by_role_and_label(Role::TextInput, NAME).focus();
        self.ui.run_steps(2);
        self.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.ui.key_press(Key::Backspace);
        self.ui.run_steps(2);
        self.ui.get_by_role_and_label(Role::TextInput, NAME).type_text(name);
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
    shop.ui.get_by_role_and_label(Role::TextInput, NAME).focus();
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

/// The files as version 0.4.0 and the test copies of 0.4.1 wrote them.
#[test]
fn a_connection_from_before_says_where_it_is() {
    const AZURE: &str = "vm.westeurope.cloudapp.azure.com";
    let mut shop = two("label-origin");
    let folder = shop.dir.join("app");
    let file = |name: &str| folder.join(name);
    let old = r#"{"cloud":{"host":"anna@old.example.com","port":7600,"cert":null,"login":null}}"#;
    let mut list = serde_json::from_str::<serde_json::Value>(&shop.list()).unwrap();
    // The connections that 0.4.0 can open too are in its list, and the other file has the rest of them.
    for one in [old.to_owned(), old.replace("anna@old.example.com", AZURE)] {
        list["databases"].as_array_mut().unwrap().push(serde_json::from_str(&one).unwrap());
    }
    std::fs::write(file("databases.json"), list.to_string()).unwrap();
    let net = |host: &str, ssh: &str| {
        format!(
            r#"{{"cloud":{{"host":"{host}","port":7600,"cert":null,"login":null,"net":{{"ssh":{ssh},"proof":null}}}}}}"#
        )
    };
    let google = r#"{"google":{"project":"shop-1","zone":"us-central1-a"}}"#;
    let through = [
        ("honk-1", google, ""),
        ("i-0abc", r#"{"command":"aws ssm start-session --target %h"}"#, r#","settings":false"#),
        (AZURE, "null", r#","settings":false"#),
    ];
    let mut more = vec![net("db.example.com", "null")];
    more.extend(through.map(|(host, proxy, settings)| {
        net("127.0.0.1", &format!(r#"{{"host":"{host}","key":null,"proxy":{proxy}{settings}}}"#))
    }));
    std::fs::write(file("connections.json"), format!(r#"{{"databases":[{}]}}"#, more.join(",")))
        .unwrap();
    shop.restart();
    shop.ui.set_size(Vec2::new(1280.0, 900.0));
    shop.ui.run_steps(30);

    for (name, origin) in [
        ("blog", "Local"),
        ("bakery", "Local"),
        ("anna@old.example.com", "Cloud"),
        ("db.example.com", "Cloud"),
        ("honk-1", "GCloud"),
        ("i-0abc", "AWS"),
        (AZURE, "Azure"),
    ] {
        let node = shop.ui.get_by_role_and_label(Role::Button, name);
        assert_eq!(node.accesskit_node().description().as_deref(), Some(origin), "{name}");
    }
    let [before, more] = ["databases.json", "connections.json"]
        .map(|name| std::fs::read_to_string(file(name)).unwrap());
    assert!(!before.contains("GCloud") && !more.contains("GCloud"), "nobody saves it");
    // The person gives another name, and the word stays.
    shop.label("honk-1", "a very long name for the shop in the cloud", "Green");
    shop.step("Save");
    for theme in [Theme::Light, Theme::Dark] {
        shop.ui.ctx.set_theme(theme);
        shop.ui.run_steps(30);
        if let Some(folder) = std::env::var_os("HONK_PICTURES").map(PathBuf::from) {
            let name = format!("30-labels-{theme:?}.png").to_lowercase();
            shop.ui.render().unwrap().save(folder.join(name)).unwrap();
        }
    }
}
