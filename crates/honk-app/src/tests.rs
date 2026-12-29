//! Tests that use the app like a person: they click, type and read the screen.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod plots;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    Event, IconData, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, Theme, TouchPhase,
    Vec2, accesskit::Role, pos2, vec2,
};
use eframe::icon_data::IconDataExt;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use honk_core::{AFTER_PURGE, Computed, Database, Field, File, QueryOptions, Type, Value};
use honk_import::demo;
use honk_plot::cloud::Layout;

use crate::add_field::AddField;
use crate::analyze::{Analysis, Mode};
use crate::app::{Action, App};
use crate::delete_history::DeleteHistory;
use crate::export::ExportView;
use crate::indexes::Indexes;
use crate::plot::PlotView;
use crate::records::Records;
use crate::rename::Rename;
use crate::rules::Rules;
use crate::scene;
use crate::share::ShareView;
use crate::stage;
use crate::theme;
use crate::workspace::View;

mod add_field;
mod cited;
mod databases;
mod delete_history;
mod edits;
mod faults;
mod help;
mod knowledge;
mod labels;
mod language;
mod large;
#[cfg(unix)]
mod live;
#[cfg(unix)]
mod person;
#[cfg(unix)]
mod remote;
mod rename;
mod system;
#[cfg(unix)]
mod tunnel;
mod values;
#[cfg(unix)]
mod web_view;

/// An app with the demo shop in a private directory. Drop removes the directory.
struct Shop {
    dir: PathBuf,
    ui: Harness<'static, App>,
}

impl Shop {
    fn new(name: &str) -> Self {
        Self::with_theme(name, Theme::Light)
    }

    fn with_theme(name: &str, look: Theme) -> Self {
        let dir = std::env::temp_dir().join(format!("honk-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shop.honk");
        demo::fill(&Database::create_with_history(&path).unwrap()).unwrap();
        let mut shop = Self { dir, ui: harness(App::new(Some(&path)), look) };
        shop.settle();
        shop
    }

    /// Waits for the work on other threads, and then for the end of the animations.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.ui.run_steps(2);
            let workspace = self.ui.state_mut().workspace();
            let dialog = workspace.indexes.as_ref().is_none_or(Indexes::is_ready)
                && workspace.rules.as_ref().is_none_or(Rules::is_ready);
            let dialog = dialog && workspace.export.as_ref().is_none_or(ExportView::is_ready);
            let dialog = dialog && workspace.add_field.as_ref().is_none_or(AddField::is_ready);
            let dialog = dialog && workspace.rename.as_ref().is_none_or(Rename::is_ready);
            let dialog = dialog && workspace.is_record_ready() && workspace.is_note_ready();
            let dialog = dialog && workspace.share.as_ref().is_none_or(ShareView::is_ready);
            let dialog =
                dialog && workspace.history.delete.as_ref().is_none_or(DeleteHistory::is_ready);
            let view = match workspace.view {
                View::Records => workspace.records.as_ref().is_none_or(Records::is_ready),
                View::Charts => workspace.analysis.as_ref().is_some_and(Analysis::is_ready),
                View::Plot => workspace.plot.as_ref().is_some_and(PlotView::is_ready),
                View::Query => workspace.query.is_ready(),
                View::LiveViews => workspace.live.is_ready(),
                View::Knowledge => workspace.knowledge.is_ready(),
                View::Import | View::History | View::Help => workspace.import.is_ready(),
            };
            if dialog && view {
                break;
            }
            assert!(Instant::now() < end, "the work on another thread does not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.ui.run_steps(90);
    }

    fn click(&mut self, label: &str) {
        self.ui.get_by_label(label).click();
        self.settle();
    }

    /// Selects a command in the menu of the collection.
    fn more(&mut self, command: &str) {
        self.click("More for this collection");
        self.click(command);
    }

    fn has(&self, text: &str) -> bool {
        self.ui.query_all_by_label_contains(text).next().is_some()
    }

    /// Finds the text of an input.
    fn has_input(&self, text: &str) -> bool {
        let mut inputs = self.ui.query_all_by_role(Role::TextInput);
        inputs.any(|input| input.value().as_deref() == Some(text))
    }

    /// Scrolls the content of the page down.
    fn scroll(&mut self, points: f32) {
        self.ui.hover_at(pos2(800.0, 600.0));
        self.ui.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, -points),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Trackpad,
            modifiers: Modifiers::NONE,
        });
        self.ui.run_steps(60);
        // Without the pointer, no chart shows its exact numbers.
        self.ui.hover_at(pos2(800.0, 4.0));
        self.ui.run_steps(4);
    }

    /// Reads one value from the database.
    fn value(&mut self, query: &str) -> String {
        let db = self.ui.state_mut().workspace().database();
        let result = db.query(query, &QueryOptions::default()).unwrap();
        result.rows[0][0].to_string()
    }

    fn go(&mut self, action: Action) {
        let ctx = self.ui.ctx.clone();
        self.ui.state_mut().workspace().go(&ctx, action);
        self.settle();
    }

    fn import(&mut self, file: PathBuf) {
        let ctx = self.ui.ctx.clone();
        let workspace = self.ui.state_mut().workspace();
        workspace.view = View::Import;
        let db = workspace.database().clone();
        workspace.import.open(&ctx, &db, file);
        self.settle();
    }

    fn show(&mut self, collection: &str, id: u64) {
        self.go(Action::ShowRecord { collection: collection.into(), id });
    }

    fn save_picture(&mut self, name: &str) {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots").join(name);
        let workspace = self.ui.state_mut().workspace();
        let mode = workspace.analysis.as_ref().map(|a| a.mode);
        let on_stage = workspace.view == View::Charts && mode == Some(Mode::Blocks);
        picture(&mut self.ui, on_stage, &path);
        if IN_DOCUMENTS.contains(&name) {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
            std::fs::write(folder.join(name), half(&mut self.ui)).unwrap();
        }
    }
}

/// The field for the free name of a database.
const NAME: &str = "Name in HonkDB, as you like. No other computer uses it";
/// The pictures that the documents show. The other ones are only for a look at the app.
const IN_DOCUMENTS: [&str; 6] =
    ["blocks.png", "charts.png", "export.png", "import.png", "query.png", "records.png"];

/// A PNG file of the window with half of the width and height: each new version of a file stays in the repository
/// for ever.
fn half(ui: &mut Harness<'static, App>) -> Vec<u8> {
    let image = ui.render().unwrap();
    let (width, height) = (image.width() / 2, image.height() / 2);
    let mut rgba = Vec::new();
    for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .map(|(right, down)| image[(2 * x + right, 2 * y + down)].0.map(u16::from));
        let [mut sum, others @ ..] = four;
        for other in others {
            sum = std::array::from_fn(|part| sum[part] + other[part]);
        }
        rgba.extend(sum.map(|part| (part / 4) as u8));
    }
    IconData { rgba, width, height }.to_png_bytes().unwrap()
}

/// The light of the stage gets clean with the number of drawn frames.
fn picture(ui: &mut Harness<'static, App>, on_stage: bool, path: &Path) {
    for _ in 0..if on_stage { stage::FRAMES } else { 0 } {
        ui.render().unwrap();
        ui.step();
    }
    ui.render().unwrap().save(path).unwrap();
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn harness(app: App, look: Theme) -> Harness<'static, App> {
    Harness::builder()
        .with_size(Vec2::new(1280.0, 820.0))
        .with_pixels_per_point(2.0)
        .with_step_dt(1.0 / 60.0)
        .with_theme(look)
        .build_eframe(|cc| {
            theme::install(&cc.egui_ctx);
            scene::install(&cc.egui_ctx, cc.wgpu_render_state.as_ref());
            app
        })
}

#[test]
fn a_page_fits_the_window_and_only_its_content_scrolls() {
    let mut shop = Shop::new("fit");
    shop.go(Action::Browse { collection: "items".into(), filter: String::new() });
    let sizes = [(900.0, 560.0), (1280.0, 800.0), (1440.0, 900.0), (2200.0, 1300.0)];
    let sizes = sizes.map(|(x, y)| vec2(x, y));
    // Each size without and with an open record.
    for (i, size) in sizes.into_iter().chain(sizes).enumerate() {
        if i == 4 {
            shop.go(Action::ShowRecord { collection: "items".into(), id: 1 });
        }
        shop.ui.set_size(size);
        for (view, first) in [(View::Records, "price"), (View::Charts, "Open as a query")] {
            shop.ui.state_mut().workspace().view = view;
            shop.settle();
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            let add = shop.ui.get_by_label("Add record").rect();
            assert!(add.width() > 10.0);
            assert!(window.contains_rect(add), "{view:?} at {size}: {add}");
            let top = |shop: &Shop| shop.ui.get_all_by_label(first).last().unwrap().rect();
            let before = top(&shop);
            assert!(before.right() <= size.x - 20.0, "{view:?} at {size}: {before}");
            // Pulls past each edge, like two fingers on a trackpad.
            // Next to an open record, a table can be wider than its room, and then it scrolls.
            let pulls = [vec2(0.0, 25.0), vec2(25.0, 0.0), vec2(-25.0, 0.0)];
            for pull in &pulls[..if i < 4 { 3 } else { 2 }] {
                let pull = *pull;
                shop.ui.hover_at((size * vec2(0.6, 0.7)).to_pos2());
                for step in 0..20 {
                    shop.ui.event(Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta: pull,
                        phase: if step == 0 { TouchPhase::Start } else { TouchPhase::Move },
                        source: MouseWheelSource::Trackpad,
                        modifiers: Modifiers::NONE,
                    });
                    shop.ui.step();
                }
                assert_eq!(top(&shop), before, "{view:?} at {size} moved with {pull}");
            }
        }
    }
}

#[test]
fn the_command_menu_opens_a_view_with_the_keyboard() {
    let mut shop = Shop::new("command");
    shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
    shop.settle();
    shop.ui.event(Event::Text("ord charts".into()));
    shop.settle();
    shop.ui.key_press(Key::Enter);
    shop.settle();
    let workspace = shop.ui.state_mut().workspace();
    assert_eq!(workspace.view, View::Charts);
    assert_eq!(workspace.records.as_ref().unwrap().collection, "orders");
}

#[test]
fn a_link_opens_the_record_and_back_returns() {
    let mut shop = Shop::new("links");
    shop.show("orders", 7);
    assert!(shop.has("Record 7 in orders"));
    let customer = shop.value("orders | where id = 7 | select customer.name");
    let id = shop.value("orders | where id = 7 | select customer");
    // The table is on another collection, so only the panel can show this link.
    shop.ui.get_all_by_role_and_label(Role::Link, &customer).last().unwrap().click();
    shop.settle();
    assert!(shop.has(&format!("Record {id} in customers")));
    shop.click("Back to orders 7");
    assert!(shop.has("Record 7 in orders"));
}

#[test]
fn an_edit_is_saved_only_after_the_button() {
    let mut shop = Shop::new("edit");
    shop.show("customers", 3);
    shop.click("Edit");
    let old = shop.value("customers | where id = 3 | select name");
    shop.ui.get_by_label_contains("name  (").focus();
    shop.settle();
    shop.ui.key_press(Key::End);
    shop.ui.get_by_label_contains("name  (").type_text("X");
    shop.settle();
    assert_eq!(shop.value("customers | where id = 3 | select name"), old);
    // Another record must not discard the changes.
    shop.show("customers", 4);
    assert!(shop.has("Save or discard these changes first."));
    shop.click("Save changes");
    assert_eq!(shop.value("customers | where id = 3 | select name"), format!("{old}X"));
    assert!(shop.has("Saved record 3 in customers"));
}

/// A long form hides its end, and a person must see why nothing happens.
#[test]
fn the_reason_that_an_edit_stops_is_over_the_form() {
    const REASON: &str = "Save or discard these changes first.";
    let mut shop = Shop::new("edit-reason");
    shop.show("customers", 3);
    shop.click("Edit");
    let first = shop.ui.get_by_label_contains("name  (").rect();
    assert!(!shop.has(REASON));
    shop.show("customers", 4);
    let reason = shop.ui.get_by_label(REASON).rect();
    assert!(reason.bottom() < first.bottom() && reason.top() > 0.0, "{reason} {first}");
    let field = shop.ui.get_by_label_contains("name  (").rect();
    assert!(reason.bottom() <= field.top(), "the form moves down for it");
    // The next edit starts without it.
    shop.click("Discard");
    assert!(!shop.has(REASON));
    shop.click("Edit");
    assert!(!shop.has(REASON));
}

#[test]
fn a_record_without_a_name_says_its_collection_once() {
    assert_eq!(crate::grid::name_in("orders 7", "orders", 7), "orders 7");
    assert_eq!(crate::grid::name_in("orders 7", "orders", 8), "orders 7 in orders");
    assert_eq!(crate::grid::name_in("Anna", "customers", 3), "Anna in customers");
}

/// The colors of a field and of the dialog around it must differ.
#[test]
fn a_field_differs_from_what_is_behind_it() {
    for look in [Theme::Light, Theme::Dark] {
        let shop = Shop::with_theme(&format!("field-{look:?}"), look);
        let visuals = shop.ui.ctx.style_of(look).visuals.clone();
        let field = visuals.text_edit_bg_color();
        for behind in [visuals.window_fill, visuals.panel_fill] {
            let steps =
                field.to_array().into_iter().zip(behind.to_array()).map(|(a, b)| a.abs_diff(b));
            assert!(steps.max() >= Some(12), "{look:?}: {field:?} on {behind:?}");
        }
    }
}

#[test]
fn a_collection_with_choices_gets_a_record_from_the_menu() {
    let mut shop = Shop::new("choices");
    let db = shop.ui.state_mut().workspace().database();
    let ty: Type = "choice [draft, sent, paid]".parse().unwrap();
    db.change(move |w| {
        let number = Field::new("number", Type::String).auto("B{000}");
        w.create_collection("bills", vec![Field::new("status", ty.clone()), number])
    })
    .unwrap();
    shop.go(Action::Browse { collection: "bills".into(), filter: String::new() });
    shop.click("Add record");
    shop.ui.get_by_role(Role::ComboBox).click();
    shop.settle();
    assert!(shop.has("Gets the next number"));
    shop.click("sent");
    shop.click("Save record");
    assert_eq!(shop.value("bills | select status"), "sent");
    assert_eq!(shop.value("bills | select number"), "B001");
}

#[test]
fn a_record_shows_its_file_and_can_lose_it() {
    let mut shop = Shop::new("file");
    let db = shop.ui.state_mut().workspace().database();
    db.change(|w| {
        w.create_collection("papers", vec![Field::new("scan", Type::File)])?;
        let file = File::new("invoice.pdf", None, vec![7; 48_200])?;
        w.insert("papers", None, &[Value::File(Box::new(file))])
    })
    .unwrap();
    shop.go(Action::Browse { collection: "papers".into(), filter: String::new() });
    shop.show("papers", 1);
    assert!(shop.has("Save a copy of scan"));
    shop.click("Edit");
    assert!(shop.has("Choose scan"));
    shop.click("Remove scan");
    assert!(shop.has("No file"));
    shop.click("Save changes");
    assert_eq!(shop.value("papers | select scan"), "null");
}

#[test]
fn a_delete_asks_first_and_never_breaks_a_link() {
    let mut shop = Shop::new("delete");
    shop.go(Action::Query("orders | take 1 | select customer".into()));
    let id = shop.value("orders | take 1 | select customer").parse().unwrap();
    shop.show("customers", id);
    shop.click("More for this record");
    shop.click("Delete");
    assert!(shop.has("Delete this record? You can take it back"));
    shop.click("Delete record");
    assert_eq!(shop.value("customers | agg n = count()"), "5000");
    assert!(shop.has(&format!("Record {id} in customers")));
}

#[test]
fn a_change_and_a_delete_can_be_taken_back() {
    let mut shop = Shop::new("undo");
    let db = shop.ui.state_mut().workspace().database().clone();
    let customers = db.read().unwrap().catalog().collection("customers").unwrap().clone();
    let name = customers.field("name").unwrap();
    let mut values = vec![Value::Null; customers.fields.len()];
    values[name] = Value::Str("Ada".into());
    let id = db.change(move |w| w.insert("customers", None, &values)).unwrap();
    let bo = [(name, Value::Str("Bo".into()))];
    db.change(move |w| w.update("customers", id, &bo)).unwrap();
    shop.show("customers", id);
    assert!(shop.has("Changes"));
    let query = format!("customers | where id = {id} and name = \"Ada\" | agg count()");
    let undo = |shop: &mut Shop, at: usize| {
        shop.ui.get_all_by_label("Take back").nth(at).unwrap().click();
        shop.settle();
    };
    undo(&mut shop, 0);
    assert_eq!(shop.value(&query), "1");
    // The first change has later changes, so the panel says why it stays.
    undo(&mut shop, 2);
    assert!(shop.has("changed again in change"));

    shop.click("More for this record");
    shop.click("Delete");
    shop.click("Delete record");
    assert_eq!(shop.value(&query), "0");
    shop.click("History");
    shop.ui.get_all_by_label("Show").next().unwrap().click();
    shop.settle();
    assert!(shop.has("Deleted"));
    undo(&mut shop, 0);
    assert_eq!(shop.value(&query), "1");
}

#[test]
fn delete_for_ever_tells_the_next_steps() {
    let mut shop = Shop::new("purge");
    let db = shop.ui.state_mut().workspace().database().clone();
    let customers = db.read().unwrap().catalog().collection("customers").unwrap().clone();
    let mut values = vec![Value::Null; customers.fields.len()];
    values[customers.field("name").unwrap()] = Value::Str("Ada".into());
    // No order links to these two customers.
    let ids = [(); 2].map(|()| {
        let values = values.clone();
        db.change(move |w| w.insert("customers", None, &values)).unwrap()
    });
    for (id, label) in ids.into_iter().zip(["Delete record", "Delete for ever"]) {
        shop.show("customers", id);
        shop.click("More for this record");
        shop.click("Delete");
        shop.click(label);
        assert!(shop.has(&format!("Deleted record {id} from customers")));
        assert_eq!(shop.has(AFTER_PURGE), label == "Delete for ever");
    }
}

#[test]
fn an_existing_field_gets_an_index() {
    let mut shop = Shop::new("index");
    let query = "orders | where note = \"gift wrap\" | agg count()";
    let count = shop.value(query);
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.more("Faster searches");
    assert!(shop.has("Has an index"));
    shop.click("Index note");
    assert!(shop.has("orders.note has an index now"));
    let db = shop.ui.state_mut().workspace().database();
    let result = db.query(query, &QueryOptions::default()).unwrap();
    assert_eq!(result.stats.plan, "count index orders.note");
    assert_eq!(result.rows[0][0].to_string(), count);
}

#[test]
fn a_time_zone_changes_the_shown_times() {
    let mut shop = Shop::new("zones");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        writer.create_collection("visits", vec![Field::new("start", Type::Timestamp)])?;
        let start = "2026-12-31T23:30:00Z".parse().unwrap();
        writer.insert("visits", None, &[Value::Timestamp(start)]).map(drop)
    })
    .unwrap();
    shop.go(Action::Browse { collection: "visits".into(), filter: String::new() });
    shop.ui.get_by_label_contains("Database ").click();
    shop.settle();
    shop.click("Time zone: UTC");
    let search = shop.ui.get_by_role_and_label(Role::TextInput, "City or region");
    search.focus();
    shop.settle();
    shop.ui.get_by_role_and_label(Role::TextInput, "City or region").type_text("kathm");
    shop.settle();
    shop.click("Asia/Kathmandu");
    assert!(shop.has("The time zone is Asia/Kathmandu now"));
    assert!(shop.has("2027-01-01 05:15:00+05:45"));

    // The form reads the text that it shows, and also a local time.
    shop.show("visits", 1);
    shop.click("Edit");
    shop.click("Save changes");
    assert_eq!(shop.value("visits | select start"), "2026-12-31T23:30:00Z");
}

#[test]
fn a_new_record_gets_a_calculated_default() {
    let mut shop = Shop::new("defaults");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        let fields = vec![
            Field::new("issued", Type::Date).default_value("2026-12-23"),
            Field::new("due", Type::Date),
        ];
        writer.create_collection("bills", fields)
    })
    .unwrap();
    shop.go(Action::Browse { collection: "bills".into(), filter: String::new() });
    shop.more("Rules");
    shop.click("Defaults");
    shop.click("Add a default");
    for (nth, text) in [(2, "due"), (3, "= issued + 14")] {
        // Each default has two inputs. The first ones are for the field `issued`.
        let inputs = shop.ui.get_all_by_role(Role::TextInput).count();
        let last_rows = inputs - 4;
        shop.ui.get_all_by_role(Role::TextInput).nth(last_rows + nth).unwrap().focus();
        shop.settle();
        shop.ui.get_all_by_role(Role::TextInput).nth(last_rows + nth).unwrap().type_text(text);
        shop.settle();
    }
    shop.click("Save rules");
    assert!(shop.has("Saved the rules of bills"));
    shop.click("Add record");
    shop.click("Save record");
    shop.settle();
    assert_eq!(shop.value("bills | select due"), "2027-01-06");
}

#[test]
fn an_existing_field_gets_choices_and_a_currency() {
    let mut shop = Shop::new("retype");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        let fields = vec![Field::new("state", Type::String), Field::new("price", Type::Decimal)];
        writer.create_collection("bills", fields)?;
        for state in ["draft", "sent"] {
            writer.insert("bills", None, &[Value::Str(state.into()), Value::Null])?;
        }
        Ok(())
    })
    .unwrap();
    let ty = |field: &str| {
        let catalog = db.read().unwrap().catalog().clone();
        let bills = catalog.collection("bills").unwrap();
        bills.fields.iter().find(|f| f.name == field).unwrap().ty.to_string()
    };
    let write = |shop: &mut Shop, label: &str, text: &str| {
        shop.click(label);
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        shop.ui.get_by_role_and_label(Role::TextInput, label).type_text(text);
        shop.settle();
    };
    shop.go(Action::Browse { collection: "bills".into(), filter: String::new() });
    shop.more("Rules");
    shop.ui.get_all_by_role(Role::ComboBox).next().unwrap().click();
    shop.settle();
    shop.click("Choice");
    shop.ui.get_all_by_role(Role::ComboBox).nth(1).unwrap().click();
    shop.settle();
    shop.click("Money");
    write(&mut shop, "Choices, in their order (state)", "draft, paid");
    shop.click("Save rules");
    // One record has a text that is not in the list, so nothing changes.
    assert!(shop.has("sent"));
    assert_eq!((ty("state"), ty("price")), ("string".into(), "decimal".into()));
    write(&mut shop, "Choices, in their order (state)", "draft, sent");
    shop.click("Save rules");
    assert!(shop.has("Saved the rules of bills"));
    assert_eq!((ty("state"), ty("price")), ("choice [draft, sent]".into(), "money EUR".into()));

    // A new name for a choice.
    shop.more("Rules");
    write(&mut shop, "Choices, in their order (state)", "draft, mailed");
    assert!(shop.has("Records with 'sent' get"));
    shop.ui.get_all_by_role(Role::ComboBox).last().unwrap().click();
    shop.settle();
    shop.click("mailed");
    shop.click("Save rules");
    assert!(shop.has("Saved the rules of bills"));
    assert_eq!(shop.value("bills | where state = \"mailed\" | agg count()"), "1");
}

#[test]
fn an_existing_collection_gets_a_check() {
    let mut shop = Shop::new("rules");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.more("Rules");
    shop.click("Checks");
    shop.click("Add a check");
    let write = |shop: &mut Shop, text: &str| {
        shop.ui.get_all_by_role(Role::TextInput).nth_back(1).unwrap().focus();
        shop.settle();
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        shop.ui.get_all_by_role(Role::TextInput).nth_back(1).unwrap().type_text(text);
        shop.settle();
        shop.click("Save rules");
    };
    // Some orders break the first check, and the error gives their ids.
    write(&mut shop, "total > 100");
    assert!(shop.has("records of orders break the check 'total > 100'"));
    write(&mut shop, "total >= 0");
    assert!(shop.has("Saved the rules of orders"));
    let db = shop.ui.state_mut().workspace().database().clone();
    let catalog = db.read().unwrap().catalog().clone();
    assert_eq!(catalog.collection("orders").unwrap().checks[0].condition, "total >= 0");

    // The window opens with the rules that are there, and keeps them.
    shop.more("Rules");
    shop.click("Unique together");
    shop.click("Add a group");
    let count = shop.ui.get_all_by_role(Role::TextInput).count();
    shop.ui.get_all_by_role(Role::TextInput).nth(count - 1).unwrap().focus();
    shop.settle();
    let input = shop.ui.get_all_by_role(Role::TextInput).nth(count - 1).unwrap();
    input.type_text("customer, placed, total, note");
    shop.settle();
    shop.click("Save rules");
    assert!(shop.has("Saved the rules of orders"));
    let catalog = db.read().unwrap().catalog().clone();
    let orders = catalog.collection("orders").unwrap();
    assert_eq!(orders.together[0].fields, ["customer", "placed", "total", "note"]);
    assert_eq!(orders.checks.len(), 1);

    // One name and one rule for each part.
    let mut add = |part: &str, button: &str, rule: &str| {
        shop.more("Rules");
        shop.click(part);
        shop.click(button);
        for (from_end, text) in [(1, "tidy"), (0, rule)] {
            let input =
                |shop: &Shop| shop.ui.get_all_by_role(Role::TextInput).count() - 1 - from_end;
            let place = input(&shop);
            shop.ui.get_all_by_role(Role::TextInput).nth(place).unwrap().focus();
            shop.settle();
            shop.ui.get_all_by_role(Role::TextInput).nth(place).unwrap().type_text(text);
            shop.settle();
        }
        shop.click("Save rules");
        assert!(shop.has("Saved the rules of orders"));
    };
    let trigger = "on delete do delete orders where note = old.note";
    add("Triggers", "Add a trigger", trigger);
    let schedule = "every day at 09:00 do delete orders where total = 0";
    add("Schedules", "Add a scheduled action", schedule);
    let role = "read products; write orders where total < 1000";
    add("Roles", "Add a role", role);
    let catalog = db.read().unwrap().catalog().clone();
    assert_eq!(catalog.collection("orders").unwrap().triggers[0].rule, trigger);
    assert_eq!(catalog.schedules[0].rule, schedule);
    assert_eq!(catalog.roles[0].rule, role);
}

#[test]
fn a_computed_field_is_in_the_table_and_in_the_record() {
    let mut shop = Shop::new("computed");
    let db = shop.ui.state_mut().workspace().database();
    let field = Computed { name: "with_tax".into(), expression: "total * 1.2".into() };
    db.change(move |w| w.set_computed("orders", vec![field.clone()])).unwrap();
    let value = shop.value("orders | where id = 7 | select with_tax");
    shop.go(Action::Browse { collection: "orders".into(), filter: "id = 7".into() });
    assert!(shop.has("with_tax"));
    assert!(shop.has(&value));
    shop.show("orders", 7);
    assert!(shop.ui.query_all_by_label_contains("with_tax").count() > 1);
}

#[test]
fn tab_fills_in_a_suggestion_only_while_the_hint_shows() {
    let mut shop = Shop::new("autofill");
    let hint = "Press Tab to autofill";
    let is_focused = |shop: &Shop| shop.ui.get_by_role(Role::MultilineTextInput).is_focused();
    shop.click("Ask a query");
    shop.ui.get_by_role(Role::MultilineTextInput).focus();
    shop.settle();
    assert!(!shop.has(hint), "nothing is typed, so Tab must leave the editor");
    // One frame for each key: a person can press Tab before the app draws again.
    shop.ui.event(Event::Text("custo".into()));
    shop.ui.step();
    assert!(shop.has(hint));
    shop.ui.key_press(Key::Tab);
    shop.ui.step();
    shop.settle();
    assert_eq!(shop.ui.state_mut().workspace().query.text(), "customers");
    assert!(is_focused(&shop) && !shop.has(hint));

    shop.ui.event(Event::Text(" | wh".into()));
    shop.settle();
    assert!(shop.has(hint));
    shop.ui.key_press(Key::Escape);
    shop.settle();
    assert!(is_focused(&shop) && !shop.has(hint));
    shop.ui.key_press(Key::Tab);
    shop.settle();
    assert!(!is_focused(&shop), "Tab must leave the editor after Escape");

    shop.ui.get_by_role(Role::MultilineTextInput).focus();
    shop.settle();
    assert!(shop.has(hint));
    shop.ui.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    shop.settle();
    assert!(!is_focused(&shop), "Shift+Tab must always leave the editor");
    assert_eq!(shop.ui.state_mut().workspace().query.text(), "customers | wh");
}

#[test]
fn a_wrong_name_in_a_query_has_a_correction() {
    let mut shop = Shop::new("query");
    shop.click("Ask a query");
    shop.ui.get_by_role(Role::MultilineTextInput).focus();
    shop.settle();
    shop.ui.get_by_role(Role::MultilineTextInput).type_text("orders | where totl > 100 | take 5");
    shop.ui.run_steps(2);
    shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    shop.settle();
    assert!(shop.has("did you mean 'total'?"));
    shop.click("Use total");
    assert!(shop.has("5 rows in"));
}

#[test]
fn a_file_becomes_a_collection_with_links() {
    let mut shop = Shop::new("import");
    let file = shop.dir.join("Phone Calls.csv");
    std::fs::write(&file, "customer,when,minutes\n12,2025-01-31,4\n15,2025-02-01,7\n").unwrap();
    shop.import(file);
    shop.click("Import 2 records");
    assert!(shop.has("Imported 2 records"));
    let query = "phone_calls | where when = \"2025-02-01\" | select customer.id";
    assert_eq!(shop.value(query), "15");
}

#[test]
fn a_column_of_a_file_becomes_a_choice() {
    let mut shop = Shop::new("import-choice");
    let file = shop.dir.join("bills.csv");
    std::fs::write(&file, "state,total\nsent,1\ndraft,2\nsent,3\n").unwrap();
    shop.import(file);
    let types: Vec<_> = shop.ui.get_all_by_role(Role::ComboBox).map(|n| n.value()).collect();
    let text = types.iter().position(|value| value.as_deref() == Some("Text"));
    shop.ui.get_all_by_role(Role::ComboBox).nth(text.unwrap()).unwrap().click();
    shop.settle();
    shop.click("Choice");
    shop.click("Import 3 records");
    assert!(shop.has("Imported 3 records"));
    let db = shop.ui.state_mut().workspace().database().clone();
    let catalog = db.read().unwrap().catalog().clone();
    let bills = catalog.collection("bills").unwrap();
    assert_eq!(bills.fields[0].ty.to_string(), "choice [sent, draft]");
}

#[test]
fn a_recipe_adds_a_field_only_after_a_yes() {
    let mut shop = Shop::new("import-fields");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        writer.create_collection("notes", vec![Field::new("title", Type::String)])?;
        let role =
            |name: &str, rule: &str| honk_core::Role { name: name.into(), rule: rule.into() };
        writer.set_roles(vec![role("staff", "read notes"), role("boss", "write notes")])
    })
    .unwrap();
    let file = shop.dir.join("notes.csv");
    std::fs::write(&file, "title,phone\nCall,12 34\n").unwrap();
    let recipe = shop.dir.join("notes.recipe");
    std::fs::write(&recipe, "new fields phone\ninto notes\n").unwrap();
    shop.import(file);
    shop.import(recipe);
    let fields = || db.read().unwrap().catalog().collection("notes").unwrap().fields.len();

    assert!(shop.has("adds fields to notes: phone"));
    assert!(shop.has("Can read them: staff, boss. Can write them: boss."));
    assert!(shop.has("Will be added: "));
    assert!(!shop.has("has no field"));
    shop.click("Import 1 records");
    assert_eq!((fields(), shop.has("Imported 1 records")), (1, false));
    shop.click(crate::import_fields::YES);
    shop.click("Import 1 records");
    assert!(shop.has("Imported 1 records"));
    assert_eq!(fields(), 2);
}

/// The preview reads the first 5,000 rows, and the last row changes the type of the field.
#[test]
fn an_import_asks_again_when_all_rows_give_another_type() {
    let mut shop = Shop::new("import-types");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|writer| {
        writer.create_collection("notes", vec![Field::new("title", Type::String)]).map(drop)
    })
    .unwrap();
    let file = shop.dir.join("notes.csv");
    let rows = "Call,12\n".repeat(5_000);
    std::fs::write(&file, format!("title,phone\n{rows}Call,ask Ann\n")).unwrap();
    let recipe = shop.dir.join("notes.recipe");
    std::fs::write(&recipe, "new fields phone\ninto notes\n").unwrap();
    shop.import(file);
    shop.import(recipe);
    let import = |shop: &mut Shop| {
        shop.ui.get_by_label_contains("Import about").click();
        shop.settle();
    };
    let fields = || db.read().unwrap().catalog().collection("notes").unwrap().fields.len();

    assert!(shop.has("adds fields to notes: phone") && !shop.has("phone: Text"));
    shop.click(crate::import_fields::YES);
    import(&mut shop);
    assert!(shop.has("Nothing was saved") && shop.has("phone: Text"));
    assert_eq!((fields(), shop.value("notes | agg count()")), (1, "0".into()));
    // The earlier yes was for another type.
    import(&mut shop);
    assert_eq!(fields(), 1);
    shop.click(crate::import_fields::YES);
    import(&mut shop);
    assert!(shop.has("Imported 5,001 records"));
    assert_eq!((fields(), shop.value("notes | agg count()")), (2, "5001".into()));
}

#[test]
fn an_empty_cell_in_an_import_removes_no_file() {
    let mut shop = Shop::new("import-files");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change(|w| {
        let texts = ["code", "note"].map(|name| Field::new(name, Type::String));
        let fields = texts.into_iter().chain([Field::new("scan", Type::File)]).collect();
        w.create_collection("papers", fields)?;
        let file = File::new("a.txt", None, b"one".to_vec())?;
        let text = |text: &'static str| Value::Str(text.into());
        w.insert("papers", None, &[text("a"), text("old"), Value::File(Box::new(file))])?;
        w.insert("papers", None, &[text("b"), text("old"), Value::Null])
    })
    .unwrap();
    shop.go(Action::Browse { collection: "papers".into(), filter: String::new() });
    // The note and the content of the file of each paper.
    let papers = || {
        let view = db.read().unwrap();
        let mut papers = Vec::new();
        while let Some(paper) = view.get("papers", papers.len() as u64 + 1).unwrap() {
            let file = view.file("papers", papers.len() as u64 + 1, "scan").ok();
            let content = file.map(|file| view.content(&file).unwrap());
            papers.push((paper.value("note").unwrap().to_string(), content));
        }
        papers
    };
    let before = papers();
    let file = shop.dir.join("papers.json");
    let rows = r#"[{"code":"c","note":"new","scan":null},{"code":"b","note":"new","scan":null},
        {"code":"a","note":"new","scan":null}]"#;
    std::fs::write(&file, rows).unwrap();
    shop.import(file.clone());
    shop.ui.get_all_by_label("Key").next().unwrap().click();
    shop.settle();
    shop.click("Import 3 records");
    assert!(shop.has("record 3 of the file: column 'scan': the empty cell would remove the file"));
    assert_eq!(papers(), before);

    // A new record, a record without a file, and a cell that replaces a file.
    let filled = r#""code":"a","note":"new","scan":{"name":"b.txt","text":"two"}"#;
    std::fs::write(&file, rows.replace(r#""code":"a","note":"new","scan":null"#, filled)).unwrap();
    shop.import(file);
    shop.ui.get_all_by_label("Key").next().unwrap().click();
    shop.settle();
    shop.click("Import 3 records");
    assert!(shop.has("Imported 3 records, and replaced 1 file"));
    let new = |content: Option<&str>| ("new".to_owned(), content.map(|c| c.as_bytes().to_vec()));
    assert_eq!(papers(), [new(Some("two")), new(None), new(None)]);
}

/// A workbook as a small shop has it: a title above the orders, prices as text, and customers by
/// their email.
fn shop_workbook(path: &Path) {
    let mut book = rust_xlsxwriter::Workbook::new();
    let people = ["Ann Lee", "Bo Chen", "Cy Diaz", "Di Evans", "Ed Fox", "Flo Garcia", "Gus Hall"];
    let email = |name: &str| format!("{}@example.org", name[..3].trim().to_lowercase());
    let sheet = book.add_worksheet().set_name("Clients").unwrap();
    sheet.write_row(0, 0, ["Full name", "Email", "City"]).unwrap();
    for (row, name) in (1..).zip(people) {
        let city = ["Oslo", "Lima", "Kyiv"][row as usize % 3];
        sheet.write_row(row, 0, [name, &email(name), city]).unwrap();
    }
    let sheet = book.add_worksheet().set_name("Bills 2026").unwrap();
    sheet.write(0, 0, "Bills of the shop").unwrap();
    sheet.write_row(2, 0, ["Bill No", "Client", "Total", "Paid on", "State"]).unwrap();
    for i in 0..40_u32 {
        let total = format!("$1,{:03}.50", i * 7);
        let day = format!("{}.{}.2026", i % 28 + 1, i % 12 + 1);
        let state = ["paid", "open", "late"][i as usize % 3];
        let number = format!("B-{:03}", i + 1);
        let client = email(people[i as usize % people.len()]);
        sheet.write_row(3 + i, 0, [&number, &client, &total, &day, state]).unwrap();
    }
    let sheet = book.add_worksheet().set_name("Notes").unwrap();
    sheet.write_column(0, 0, ["Remember", "Call the bank"]).unwrap();
    book.save(path).unwrap();
}

#[test]
fn an_excel_file_with_several_tabs_becomes_linked_collections() {
    let mut shop = Shop::new("import-excel");
    let file = shop.dir.join("shop.xlsx");
    shop_workbook(&file);
    shop.import(file);
    shop.click("Notes");
    shop.click("Import this tab");
    shop.click("Bills 2026");
    assert!(shop.has_input("number total"));
    // A column of the list gets another name, and a step leaves out a part of the rows.
    shop.click("Leave out bill_no");
    assert!(shop.has_input("drop bill_no"));
    shop.click("Import 47 records from 2 tabs");
    assert!(shop.has("Imported 47 records from 2 tabs"));
    let query = "bills_2026 | where client.full_name = \"Bo Chen\" and state = \"open\" \
                 | agg sum(total)";
    assert_eq!(shop.value(query), "2162");
    assert_eq!(shop.value("bills_2026 | sort -paid_on | select paid_on | take 1"), "2026-12-24");
}

#[test]
fn a_query_becomes_an_excel_file() {
    let mut shop = Shop::new("export");
    let query = "orders | where status = \"paid\" | select id, customer.name, total | take 9";
    shop.go(Action::Query(query.into()));
    shop.click("Export");
    shop.ui.get_all_by_role(Role::TextInput).last().unwrap().focus();
    shop.ui.run_steps(2);
    shop.ui.get_all_by_role(Role::TextInput).last().unwrap().type_text("drop customer_name");
    shop.ui.run_steps(2);
    shop.click("Add this step");
    assert!(shop.has_input("drop customer_name"));
    let path = shop.dir.join("paid.xlsx");
    std::fs::write(&path, "an earlier file").unwrap();
    let ctx = shop.ui.ctx.clone();
    shop.ui.state_mut().workspace().export_to(&ctx, path.clone());
    shop.settle();
    assert!(shop.has("Exported 9 rows to paid.xlsx"));
    let tabs = honk_import::read_tabs(&path).unwrap();
    let table = tabs[0].source(1).unwrap();
    assert_eq!((table.names.join(" "), table.rows.len()), ("id total".into(), 9));
    assert!(!shop.dir.join("paid.xlsx.part").exists());
}

#[test]
fn a_damaged_file_gives_a_message() {
    let dir = std::env::temp_dir().join(format!("honk-app-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.honk");
    std::fs::write(&path, vec![7; 20_000]).unwrap();
    let mut ui = harness(App::new(Some(&path)), Theme::Light);
    ui.run_steps(5);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(ui.query_by_label_contains("Cannot open bad.honk").is_some());
}

/// The mean difference of two pictures, for each color from 0 to 255.
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

/// The blocks had grain after each movement, and a part outside of the window pressed them flat.
#[test]
#[ignore = "it needs a graphics card"]
fn blocks_keep_their_form_and_have_no_grain() {
    let mut shop = Shop::with_theme("blocks", Theme::Dark);
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    shop.click("3D blocks");
    let quick = shop.ui.render().unwrap();
    for _ in 0..stage::FRAMES {
        shop.ui.step();
        shop.ui.render().unwrap();
    }
    let clean = shop.ui.render().unwrap();
    let change = difference(&quick, &clean);
    assert!(change < 3.0, "the quick drawing differs from the clean one by {change}");
    shop.ui.hover_at(pos2(700.0, 500.0));
    shop.ui.run_steps(2);
    let change = difference(&shop.ui.render().unwrap(), &clean);
    assert!(change < 1.0, "the pointer changes the picture by {change}");
}

#[test]
fn each_collection_with_data_has_charts_without_an_empty_view() {
    let mut shop = Shop::new("views");
    for name in ["customers", "products", "orders", "items"] {
        shop.go(Action::Browse { collection: name.into(), filter: String::new() });
        shop.click("Charts");
        for view in ["3D blocks", "3D records"] {
            shop.click(view);
            assert!(!shop.has("Nothing to chart yet"), "{name}: {view}");
        }
        let text = shop.has("records, one point each") || shop.has("points, one for every");
        assert!(text, "{name} has no points");
    }
}

/// Writes the pictures of the documentation. It needs a graphics card.
#[test]
#[ignore = "it measures, and it needs --release"]
fn measure_frames() {
    let mut shop = Shop::with_theme("speed", Theme::Dark);
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    for view in ["Records", "Charts", "3D blocks", "3D records"] {
        shop.click(view);
        let start = Instant::now();
        for _ in 0..200 {
            shop.ui.step();
        }
        let layout = start.elapsed() / 200;
        shop.ui.render().unwrap();
        let start = Instant::now();
        for _ in 0..20 {
            // Without a step, the harness returns the last picture again.
            shop.ui.step();
            shop.ui.render().unwrap();
        }
        // This includes the copy of 4 million pixels to memory, which a window does not need.
        println!("{view}: layout {layout:?}, picture with copy {:?}", start.elapsed() / 20);
    }
}

#[test]
fn a_file_of_the_first_format_can_be_upgraded() {
    let dir = std::env::temp_dir().join(format!("honk-app-upgrade-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.honk");
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("../honk-core/tests/files/version-1.honk");
    std::fs::copy(old, &path).unwrap();
    let mut shop = Shop { dir, ui: harness(App::new(Some(&path)), Theme::Light) };
    shop.settle();
    assert!(shop.ui.state_mut().workspace().database().is_old_format());

    shop.ui.get_by_label("Upgrade the file").click();
    shop.ui.run_steps(2);
    let end = Instant::now() + Duration::from_secs(20);
    while !shop.ui.state().is_open() {
        assert!(Instant::now() < end, "the upgrade does not end");
        std::thread::sleep(Duration::from_millis(5));
        shop.ui.run_steps(1);
    }
    shop.settle();
    assert!(!shop.ui.state_mut().workspace().database().is_old_format());
    assert!(!shop.has("Upgrade the file"));
    assert_eq!(shop.value("orders | agg count()"), "3");
    assert!(shop.dir.join("old.honk.before-upgrade").exists());
}

#[test]
fn the_history_opens_the_records_of_an_earlier_time() {
    let mut shop = Shop::new("earlier");
    let db = shop.ui.state_mut().workspace().database().clone();
    let last = db.read().unwrap().changes(None, 1).unwrap()[0].number;
    db.change(|writer| {
        let name = writer.catalog().collection("customers")?.field("name")?;
        writer.update("customers", 1, &[(name, Value::Str("Zoe".into()))])
    })
    .unwrap();
    shop.click("History");
    shop.ui.get_all_by_label("Show").next().unwrap().click();
    shop.settle();
    shop.click("See all customers as they were after this change");
    let query = &shop.ui.state_mut().workspace().query;
    assert!(query.is_ready());
    assert_eq!(query.text(), format!("customers as of change {}", last + 1));
}

#[test]
fn the_charts_say_what_caused_a_change() {
    let mut shop = Shop::new("causes");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    // The example data ends today, so the last month and its largest group change with the date.
    assert!(shop.has(" the rise in ") || shop.has(" the fall in "), "no cause");
    assert!(shop.has("The top 20% of customers make "), "no share");
    if let Some(folder) = std::env::var_os("HONK_PICTURES").map(PathBuf::from) {
        for i in 0..3 {
            shop.scroll(640.0);
            shop.ui.render().unwrap().save(folder.join(format!("charts-{i}.png"))).unwrap();
        }
    }
}

#[test]
#[ignore = "it changes docs/screenshots, and writes all pictures into target/screenshots"]
fn take_screenshots() {
    let mut start = harness(App::new(None), Theme::Dark);
    start.run_steps(90);
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
    std::fs::create_dir_all(&folder).unwrap();
    picture(&mut start, true, &folder.join("start.png"));

    let mut shop = Shop::new("pictures");
    shop.go(Action::Query(
        "orders | where status = \"paid\" | group customer.country | agg revenue = sum(total), \
         orders = count() | sort -revenue"
            .into(),
    ));
    shop.save_picture("query.png");

    let file = shop.dir.join("shop.xlsx");
    shop_workbook(&file);
    shop.import(file);
    shop.click("Bills 2026");
    shop.save_picture("import.png");
    shop.go(Action::Export("orders | where status = \"paid\"".into()));
    shop.save_picture("export.png");
    shop.ui.state_mut().workspace().export = None;
    shop.go(Action::Browse { collection: "orders".into(), filter: "total > 100".into() });
    shop.show("orders", 7);
    shop.save_picture("records.png");

    let mut dark = Shop::with_theme("dark", Theme::Dark);
    dark.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    dark.save_picture("records-dark.png");
    dark.click("Charts");
    dark.save_picture("charts.png");
    dark.scroll(640.0);
    dark.save_picture("charts-why.png");
    dark.scroll(-640.0);
    dark.click("3D blocks");
    dark.save_picture("blocks.png");
    dark.click("3D records");
    for (layout, name) in [
        (Layout::Space, "space"),
        (Layout::Stacks, "stacks"),
        (Layout::Flat, "flat"),
        (Layout::Ring, "year"),
    ] {
        dark.click(match layout {
            Layout::Space => "Space",
            Layout::Stacks => "Stacks",
            Layout::Flat => "Plane",
            _ => "Year",
        });
        dark.save_picture(&format!("{name}.png"));
    }
    dark.ui.key_press_modifiers(Modifiers::COMMAND, Key::K);
    dark.settle();
    dark.save_picture("command.png");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    shop.save_picture("charts-light.png");
    shop.click("3D blocks");
    shop.save_picture("blocks-light.png");
    shop.click("3D records");
    shop.save_picture("space-light.png");
    shop.click("Records");
    shop.more("Faster searches");
    shop.save_picture("index.png");
    shop.click("Done");
    shop.more("Rules");
    shop.click("Checks");
    shop.click("Add a check");
    shop.save_picture("rules.png");
    shop.ui.key_press(Key::Escape);
    shop.settle();
    history_pictures(&mut shop);
}

/// Shows the work of a person and of an agent.
fn history_pictures(shop: &mut Shop) {
    let db = shop.ui.state_mut().workspace().database().clone();
    let schema = db.read().unwrap().catalog().collection("orders").unwrap().clone();
    let status = schema.field("status").unwrap();
    let sign = |by: &'static str, reason: Option<&'static str>, place, text: &'static str| {
        db.change(move |writer| {
            writer.sign(by, reason);
            writer.update("orders", 7, &[(status, Value::Choice(place, text.into()))])
        })
        .unwrap();
    };
    sign("Maria", None, 0, "open");
    sign("invoice-agent", Some("the bank confirmed the payment"), 1, "paid");
    shop.go(Action::Browse { collection: "orders".into(), filter: "total > 100".into() });
    shop.show("orders", 7);
    shop.save_picture("record-history.png");
    shop.click("History");
    shop.ui.get_all_by_label("Show").next().unwrap().click();
    shop.settle();
    shop.save_picture("history.png");
}

#[test]
fn an_encrypted_database_opens_with_its_password() {
    let dir = std::env::temp_dir().join(format!("honk-app-unlock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shop.honk");
    let secret = honk_core::Secret::new_password("correct horse battery").unwrap();
    demo::fill(&Database::create_with_history_as(&path, Some(&secret)).unwrap()).unwrap();
    let mut ui = harness(App::new(Some(&path)), Theme::Light);
    let enter = |ui: &mut Harness<'static, App>, password: &str| {
        ui.run_steps(3);
        ui.get_by_role(Role::PasswordInput).type_text(password);
        ui.run_steps(2);
        ui.get_by_label("Unlock").click();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            ui.run_steps(2);
            let is_open = ui.state().is_open();
            let is_wrong = ui.query_all_by_label_contains("password or the key").next().is_some();
            if is_open || is_wrong {
                return is_open;
            }
            assert!(Instant::now() < end, "the database does not open");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(!enter(&mut ui, "something else, wrong"));
    if let Ok(path) = std::env::var("HONK_PICTURE") {
        picture(&mut ui, false, Path::new(&path));
    }
    assert!(enter(&mut ui, "correct horse battery"));
    drop(ui);
    let _ = std::fs::remove_dir_all(dir);
}
