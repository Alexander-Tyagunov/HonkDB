//! Several databases in one window.

use std::sync::Arc;

use eframe::egui::{DroppedFile, ThemePreference};

use super::*;
use crate::known::{Known, List};

/// A file that the person drops on the window.
#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

const NAMES: [&str; 2] = ["blog", "bakery"];

/// An app that knows two closed databases, each with one collection.
pub(super) fn two(name: &str) -> Shop {
    let dir = std::env::temp_dir().join(format!("honk-app-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let list = List::at(dir.join("app/databases.json"));
    for (name, collection) in NAMES.into_iter().zip(["posts", "cakes"]) {
        let path = dir.join(name).with_extension("honk");
        let db = Database::create_with_history(&path).unwrap();
        db.change(|writer| {
            writer.create_collection(collection, vec![Field::new("title", Type::String)])
        })
        .unwrap();
        list.add(&Known::File(path)).unwrap();
    }
    let ui = harness(App::new(None).with_list(list), Theme::Light);
    let mut shop = Shop { dir, ui };
    shop.ui.run_steps(5);
    shop
}

impl Shop {
    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name).with_extension("honk")
    }

    pub(super) fn list(&self) -> String {
        std::fs::read_to_string(self.dir.join("app/databases.json")).unwrap()
    }

    /// Clicks on a database in the list and waits until it is open.
    pub(super) fn open_listed(&mut self, name: &str) {
        self.ui.get_by_label(name).click();
        self.wait_until_open();
    }

    /// Drops a file on the window.
    pub(super) fn drop_file(&mut self, path: PathBuf) {
        self.ui.input_mut().dropped_files.push(Arc::new(Dropped(path)));
        self.wait_until_open();
    }

    pub(super) fn wait_until_open(&mut self) {
        self.ui.run_steps(2);
        let end = Instant::now() + Duration::from_secs(20);
        while !self.ui.state().is_open() {
            assert!(Instant::now() < end, "the database does not open");
            std::thread::sleep(Duration::from_millis(5));
            self.ui.run_steps(2);
        }
        self.settle();
    }

    fn has_query(&self, text: &str) -> bool {
        let input = self.ui.get_by_role(Role::MultilineTextInput);
        input.value().as_deref() == Some(text)
    }

    pub(super) fn step(&mut self, label: &str) {
        self.ui.get_by_role_and_label(Role::Button, label).click();
        self.ui.run_steps(30);
    }
}

#[test]
fn two_databases_are_open_in_one_window() {
    let mut shop = two("two");
    // A database of the list is free for other programs until the person opens it.
    for name in NAMES {
        assert!(shop.has(name));
        drop(Database::open(shop.path(name)).unwrap());
    }
    shop.open_listed("blog");
    shop.open_listed("bakery");
    for name in NAMES {
        assert!(Database::open(shop.path(name)).is_err(), "{name} is open here");
    }
    assert!(shop.has("Database bakery.honk"));
    shop.click("Add record");
    assert!(shop.ui.state_mut().workspace().is_editing());

    // The collections of the other one are in the list too, and the edit stays.
    shop.click("posts");
    assert!(shop.has("Database blog.honk"));
    assert!(!shop.ui.state_mut().workspace().is_editing());
    shop.click("More for bakery");
    shop.click("Close it");
    assert!(shop.has("Save or discard these changes first."));
    assert!(shop.has("Database bakery.honk"));

    // Each change goes to the database that the window shows.
    shop.click("posts");
    shop.click("New collection");
    assert!(shop.has("New collection"));
    shop.ui.key_press(Key::Escape);
    shop.settle();
    shop.click("More for blog");
    shop.step("Close it");
    drop(Database::open(shop.path("blog")).unwrap());
    // The other one is still open, so the window shows it.
    assert!(shop.has("Database bakery.honk") && shop.has("blog") && !shop.has("posts"));
    shop.click("Discard");
    shop.click("More for bakery");
    shop.step("Close it");
    assert!(!shop.ui.state().is_open());
}

#[test]
fn the_text_of_one_database_does_not_come_back_in_another() {
    let mut shop = two("undo");
    for (name, text) in NAMES.into_iter().zip(["posts | take 1", "cakes | take 2"]) {
        shop.open_listed(name);
        shop.ui.state_mut().workspace().view = View::Query;
        shop.settle();
        shop.ui.get_by_role(Role::MultilineTextInput).focus();
        shop.ui.run_steps(2);
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        shop.ui.get_by_role(Role::MultilineTextInput).type_text(text);
        // The input keeps a step only when the text stays the same for a moment.
        shop.ui.run_steps(120);
        assert!(shop.has_query(text));
    }
    for _ in 0..5 {
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        shop.ui.run_steps(2);
        assert!(!shop.has_query("posts | take 1"));
    }
    shop.ui.get_by_label("blog").click();
    shop.settle();
    assert!(shop.has_query("posts | take 1"));
}

#[test]
fn a_database_leaves_the_list_and_its_file_stays() {
    let mut shop = two("forget");
    shop.open_listed("blog");
    shop.click("More for blog");
    shop.step("Remove from the list");
    assert!(!shop.has("blog") && shop.has("bakery") && !shop.list().contains("blog"));
    drop(Database::open(shop.path("blog")).unwrap());

    // The start of the app with a file adds it again, and opens no other one.
    let (path, list) = (shop.path("blog"), List::at(shop.dir.join("app/databases.json")));
    shop.ui = harness(App::new(Some(&path)).with_list(list), Theme::Light);
    shop.settle();
    assert!(shop.has("Database blog.honk") && shop.has("bakery"));
    assert!(shop.list().contains("blog"));
    drop(Database::open(shop.path("bakery")).unwrap());

    std::fs::remove_file(shop.path("bakery")).unwrap();
    shop.step("bakery");
    let end = Instant::now() + Duration::from_secs(20);
    while !shop.has("Cannot open bakery.honk") {
        assert!(Instant::now() < end, "no text about the missing file");
        std::thread::sleep(Duration::from_millis(5));
        shop.ui.run_steps(2);
    }
    // The other one is open all the time.
    shop.click("blog");
    assert!(shop.has("Database blog.honk"));
}

#[test]
fn the_keyboard_reaches_another_database() {
    let mut shop = two("keys");
    shop.open_listed("blog");
    shop.open_listed("bakery");
    shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
    shop.settle();
    shop.click("Go to the database blog");
    assert!(shop.has("Database blog.honk"));
    if let Ok(path) = std::env::var("HONK_PICTURE") {
        picture(&mut shop.ui, false, Path::new(&path));
    }
}

#[test]
fn the_theme_stays_after_a_restart() {
    let mut shop = two("theme");
    let list = || List::at(shop.dir.join("app/databases.json"));
    let ctx = eframe::egui::Context::default();
    let preference = |ctx: &eframe::egui::Context| ctx.options(|it| it.theme_preference);
    let (first, second) = (list(), list());
    let _ = std::fs::remove_file(shop.dir.join("app/theme.txt"));
    drop(App::of_user(&ctx, None, list()));
    assert_eq!(preference(&ctx), ThemePreference::System, "without a choice");

    shop.open_listed("blog");
    let mut choose = |name: &str| {
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
        shop.settle();
        // The entry is under the end of the menu without a search.
        shop.ui.get_all_by_role(Role::TextInput).last().unwrap().type_text(name);
        shop.settle();
        shop.click(name);
    };
    choose("Change between dark and light");
    drop(App::of_user(&ctx, None, first));
    assert_eq!(preference(&ctx), ThemePreference::Dark, "the window was light");
    choose("Use the theme of the system");
    drop(App::of_user(&ctx, None, second));
    assert_eq!(preference(&ctx), ThemePreference::System);
}

/// What must be true of one database after each step.
#[derive(Clone, Copy, Default)]
struct Expected {
    is_listed: bool,
    is_open: bool,
    is_editing: bool,
}

/// Random steps in a window with three databases, next to a model of them. After each step:
///
/// - the file of a database is free for other programs exactly when it is not open here,
/// - the saved list has exactly the databases that the person did not remove,
/// - the window shows the database that the person selected, or another open one after a close, and each edit is in its own database,
/// - a database with an edit is open.
#[test]
fn random_steps_keep_the_databases_apart() {
    const DATABASES: [(&str, &str); 3] =
        [("blog", "posts"), ("bakery", "cakes"), ("garage", "cars")];
    let mut shop = two("random");
    let path = shop.path("garage");
    let db = Database::create_with_history(&path).unwrap();
    db.change(|writer| writer.create_collection("cars", vec![Field::new("title", Type::String)]))
        .unwrap();
    drop(db);
    shop.drop_file(path);
    let mut all = [Expected { is_listed: true, ..Expected::default() }; 3];
    all[2].is_open = true;
    let mut shown = Some(2);
    let mut done = [0; 6];
    // A fixed start gives the same steps each time.
    let mut random = 0x9E37_79B9_7F4A_7C15_u64;
    for step in 0..250 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let at = (random >> 8) as usize % 3;
        let (name, collection) = DATABASES[at];
        let one = all[at];
        let kind = (random >> 32) as usize % 6;
        match kind {
            0 if one.is_listed && shown != Some(at) => {
                shop.open_listed(name);
                all[at].is_open = true;
                shown = Some(at);
            }
            1 if one.is_open => {
                shop.step(collection);
                shown = Some(at);
            }
            2 if let Some(at) = shown => {
                shop.step(if all[at].is_editing { "Discard" } else { "Add record" });
                all[at].is_editing = !all[at].is_editing;
            }
            3 | 4 if one.is_listed && (kind == 4 || one.is_open) => {
                shop.step(&format!("More for {name}"));
                shop.step(if kind == 4 { "Remove from the list" } else { "Close it" });
                if one.is_editing {
                    shown = Some(at);
                } else {
                    all[at] = Expected { is_listed: kind == 3, ..Expected::default() };
                    if shown == Some(at) {
                        shown = None;
                        if shop.ui.state().is_open() {
                            let path = shop.ui.state_mut().workspace().path().to_owned();
                            shown = DATABASES.iter().position(|(name, _)| shop.path(name) == path);
                        }
                        let is_open = |at: usize| all[at].is_open;
                        assert!(shown.map_or(!all.iter().any(|one| one.is_open), is_open));
                    }
                }
            }
            5 => {
                let path = shop.path(name);
                shop.drop_file(path);
                all[at] = Expected { is_listed: true, is_open: true, ..one };
                shown = Some(at);
            }
            _ => continue,
        }
        done[kind] += 1;
        let list = shop.list();
        for ((name, _), one) in DATABASES.iter().zip(all) {
            let is_free = Database::open(shop.path(name)).is_ok();
            assert_eq!(is_free, !one.is_open, "step {step}: {name}");
            assert_eq!(list.contains(name), one.is_listed, "step {step}: {name}");
        }
        assert_eq!(shop.ui.state().is_open(), shown.is_some(), "step {step}");
        if let Some(at) = shown {
            let (path, is_editing) = (shop.path(DATABASES[at].0), all[at].is_editing);
            let workspace = shop.ui.state_mut().workspace();
            assert_eq!(workspace.path(), path, "step {step}");
            assert_eq!(workspace.is_editing(), is_editing, "step {step}");
        }
    }
    assert!(done.iter().all(|count| *count >= 10), "{done:?}");
}
