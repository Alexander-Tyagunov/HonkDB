//! Tests that use the app like a person: they click, type and read the screen.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    Color32, ColorImage, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, Theme,
    TouchPhase, Vec2, accesskit::Role, pos2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lobster_core::{Computed, Database, Field, File, QueryOptions, Type, Value};
use lobster_import::demo;
use lobster_plot::{Bars, Fields, Kind, Measure, Numbers, Plot, Source};

use crate::analyze::{Analysis, Mode};
use crate::app::{Action, App};
use crate::export::ExportView;
use crate::indexes::Indexes;
use crate::layout::Layout;
use crate::plot::PlotView;
use crate::plot_controls::{columns, fit};
use crate::records::Records;
use crate::rules::Rules;
use crate::scene;
use crate::share::{FileType, ShareView};
use crate::shot;
use crate::stage;
use crate::start::EXAMPLE;
use crate::theme;
use crate::workspace::View;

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
        let dir = std::env::temp_dir().join(format!("lobster-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shop.lobster");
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
            let dialog = dialog && workspace.share.as_ref().is_none_or(ShareView::is_ready);
            let view = match workspace.view {
                View::Records => workspace.records.as_ref().is_none_or(Records::is_ready),
                View::Charts => workspace.analysis.as_ref().is_some_and(Analysis::is_ready),
                View::Plot => workspace.plot.as_ref().is_some_and(PlotView::is_ready),
                View::Query => workspace.query.is_ready(),
                View::Import | View::History => workspace.import.is_ready(),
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

    fn count(&self, label: &str) -> usize {
        self.ui.query_all_by_label(label).count()
    }

    /// Opens the export of the first chart on the page.
    fn export_chart(&mut self) {
        self.ui.get_all_by_label("Export this chart").next().unwrap().click();
        self.settle();
    }

    /// Saves the chart of the open export without the dialog of the system.
    fn save_chart(&mut self, file: FileType, name: &str) -> PathBuf {
        let (ctx, path) = (self.ui.ctx.clone(), self.dir.join(name));
        let workspace = self.ui.state_mut().workspace();
        let share = workspace.share.as_mut().unwrap();
        share.file = file;
        share.save(&ctx, path.clone());
        if file == FileType::Png {
            workspace.share = None;
        } else {
            self.settle();
        }
        path
    }

    /// Waits until the app asks the window for its pixels. Returns the place of the chart.
    fn give_pixels(&mut self) -> Rect {
        for _ in 0..700 {
            self.ui.step();
            let white = || ColorImage::filled([2560, 1640], Color32::WHITE);
            if let Some(area) = shot::answer(&self.ui.ctx, white) {
                return area;
            }
        }
        panic!("the app does not ask for the pixels");
    }

    fn save_picture(&mut self, name: &str) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots").join(name);
        let workspace = self.ui.state_mut().workspace();
        let mode = workspace.analysis.as_ref().map(|a| a.mode);
        let on_stage = workspace.view == View::Charts && mode == Some(Mode::Blocks);
        picture(&mut self.ui, on_stage, &path);
    }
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
fn the_example_on_the_start_page_is_true() {
    let mut shop = Shop::new("example");
    let mut query = String::new();
    for (stage, rows) in EXAMPLE {
        query = if query.is_empty() { stage.into() } else { format!("{query} | {stage}") };
        assert_eq!(shop.value(&format!("{query} | agg n = count()")), rows.to_string(), "{query}");
    }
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
        for (view, first) in [(View::Records, "price"), (View::Charts, "Sum of quantity")] {
            shop.ui.state_mut().workspace().view = view;
            shop.settle();
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            let add = shop.ui.get_by_label("Add a record").rect();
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
    shop.click("Add a record");
    shop.ui.get_by_role(Role::ComboBox).click();
    shop.settle();
    assert!(shop.has("Gets the next number"));
    shop.click("sent");
    shop.click("Add record");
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
fn an_existing_field_gets_an_index() {
    let mut shop = Shop::new("index");
    let query = "orders | where note = \"gift wrap\" | agg count()";
    let count = shop.value(query);
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Faster searches");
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
    shop.click("Rules");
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
    shop.click("Add a record");
    shop.click("Add record");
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
    shop.click("Rules");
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
    shop.click("Rules");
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
    shop.click("Rules");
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
    shop.click("Rules");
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
        shop.click("Rules");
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
    let workspace = shop.ui.state_mut().workspace();
    let db = workspace.database().clone();
    workspace.export.as_mut().unwrap().start(&ctx, &db, path.clone());
    shop.settle();
    assert!(shop.has("Exported 9 rows to paid.xlsx"));
    let tabs = lobster_import::read_tabs(&path).unwrap();
    let table = tabs[0].source(1).unwrap();
    assert_eq!((table.names.join(" "), table.rows.len()), ("id total".into(), 9));
    assert!(!shop.dir.join("paid.xlsx.part").exists());
}

#[test]
fn a_damaged_file_gives_a_message() {
    let dir = std::env::temp_dir().join(format!("lobster-app-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.lobster");
    std::fs::write(&path, vec![7; 20_000]).unwrap();
    let mut ui = harness(App::new(Some(&path)), Theme::Light);
    ui.run_steps(5);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(ui.query_by_label_contains("Cannot open bad.lobster").is_some());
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
    let dir = std::env::temp_dir().join(format!("lobster-app-upgrade-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.lobster");
    let old =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../lobster-core/tests/files/version-1.lobster");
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
    assert!(shop.dir.join("old.lobster.before-upgrade").exists());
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
fn a_plot_starts_with_a_suggestion_and_shows_its_numbers() {
    let mut shop = Shop::new("plot");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    let plot = shop.ui.state_mut().workspace().plot.as_ref().unwrap();
    let shape = plot.shape().unwrap();
    assert!(shape.groups.len() > 1);
    let title = shape.title.clone();
    assert!(shop.has(&title));
    shop.click("Show the numbers");
    assert!(shop.has("Show the plot"));
    shop.click("Open as a query");
    let workspace = shop.ui.state_mut().workspace();
    assert_eq!(workspace.view, View::Query);
    assert!(workspace.query.text().starts_with("orders"));
    assert!(workspace.query.plot.is_none());
}

#[test]
fn each_kind_of_plot_gets_fields_that_fit() {
    let mut shop = Shop::new("plot-kinds");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    let kinds = [
        Kind::Bars(Bars::Plain),
        Kind::Bars(Bars::Grouped),
        Kind::Bars(Bars::Stacked),
        Kind::Bars(Bars::Share),
        Kind::Line,
        Kind::Area,
        Kind::Progression,
        Kind::Pie { donut: false },
        Kind::Pie { donut: true },
        Kind::Scatter { y: "total".into() },
        Kind::Histogram,
        Kind::Heatmap,
        Kind::Number,
    ];
    for kind in kinds {
        let workspace = shop.ui.state_mut().workspace();
        let snapshot = workspace.database().read().unwrap();
        let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
        let plot = Plot::new(Source::Collection("orders".into()), kind.clone());
        let plot = fit(&plot, &columns(&fields, snapshot.catalog()));
        let view = workspace.plot.as_mut().unwrap();
        view.plot = Some(plot);
        view.reload();
        shop.settle();
        let view = shop.ui.state_mut().workspace().plot.as_ref().unwrap();
        assert_eq!(view.reason, None, "{kind:?}");
        assert_eq!(view.shape().unwrap().kind, kind);
    }
}

#[test]
fn a_plot_that_does_not_fit_says_why() {
    let mut shop = Shop::new("plot-reason");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    let view = shop.ui.state_mut().workspace().plot.as_mut().unwrap();
    let source = Source::Collection("orders".into());
    view.plot = Some(Plot {
        x: Some("status".into()),
        measure: Measure::Avg("total".into()),
        ..Plot::new(source, Kind::Pie { donut: false })
    });
    view.reload();
    shop.settle();
    assert!(shop.has("This plot does not fit the data"));
    assert!(shop.has("needs numbers that make a total"));
}

#[test]
fn the_rows_of_a_query_become_a_plot() {
    let mut shop = Shop::new("plot-query");
    shop.go(Action::Query(
        "orders | group country = customer.country | agg revenue = sum(total)".into(),
    ));
    shop.click("Plot");
    let query = &shop.ui.state_mut().workspace().query;
    let shape = query.plot.as_ref().unwrap().shape().unwrap();
    assert_eq!(shape.x_name, "country");
    shop.click("Rows");
    assert!(shop.ui.state_mut().workspace().query.plot.is_none());
}

#[test]
fn every_chart_has_an_export() {
    let mut shop = Shop::new("export-charts");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    assert!(shop.count("Export this chart") > 4);
    assert_eq!(shop.count("Export this chart"), shop.count("Open as a query"));
    for mode in [Mode::Blocks, Mode::Records] {
        shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = mode;
        shop.settle();
        assert_eq!(shop.count("Export this chart"), 1);
    }
    shop.click("Plot");
    assert_eq!(shop.count("Export this chart"), 1);
}

#[test]
fn an_export_lists_its_fields_and_writes_the_files() {
    let mut shop = Shop::new("export-files");
    shop.go(Action::Query(
        "orders | group country = customer.country | agg revenue = sum(total)".into(),
    ));
    shop.click("Plot");
    let view = shop.ui.state_mut().workspace().query.plot.as_mut().unwrap();
    view.plot.as_mut().unwrap().measure = Measure::Sum("revenue".into());
    view.reload();
    shop.settle();
    shop.export_chart();
    assert!(shop.has("These fields leave the database"));
    assert!(shop.has("country, Sum of revenue"));
    assert!(!shop.has("The file has the exact numbers behind the rounded ones"));
    let path = shop.save_chart(FileType::Csv, "rounded.csv");
    assert!(shop.has("Saved rounded.csv"));
    let rounded = std::fs::read_to_string(path).unwrap();
    assert!(rounded.starts_with("country,Sum of revenue"));
    // The plot is still there after an export.
    assert!(shop.ui.state_mut().workspace().query.plot.is_some());

    shop.export_chart();
    let workspace = shop.ui.state_mut().workspace();
    let share = workspace.share.as_mut().unwrap();
    (share.file, share.numbers) = (FileType::Csv, Numbers::Exact);
    shop.settle();
    assert!(shop.has("The file has the exact numbers behind the rounded ones"));
    let exact = std::fs::read_to_string(shop.save_chart(FileType::Csv, "exact.csv")).unwrap();
    assert_eq!(exact.lines().count(), rounded.lines().count());
    assert_ne!(exact, rounded);

    shop.export_chart();
    let path = shop.save_chart(FileType::Svg, "plot.svg");
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.starts_with("<svg") && !svg.contains("<script") && !svg.contains("href"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_picture_has_the_chart_and_nothing_around_it() {
    let mut shop = Shop::new("export-picture");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    // The list of collections on the left has the name of the file.
    let page = Rect::from_min_max(pos2(236.0, 0.0), pos2(1280.0, 820.0));
    for (mode, name) in
        [(Mode::Flat, "flat.png"), (Mode::Blocks, "blocks.png"), (Mode::Records, "records.png")]
    {
        shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = mode;
        shop.settle();
        let buttons = shop.count("Export this chart");
        shop.export_chart();
        let path = shop.save_chart(FileType::Png, name);
        let area = shop.give_pixels();
        assert!(page.contains_rect(area), "{area:?}");
        // The chart of the picture has no buttons, and the dialog is gone.
        assert_eq!(shop.count("Export this chart"), buttons - 1);
        assert!(!shop.has("These fields leave the database"));
        assert!(!shop.has("Back to the first view"));
        let end = Instant::now() + Duration::from_secs(20);
        while !path.exists() {
            assert!(Instant::now() < end, "there is no file");
            shop.ui.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(std::fs::read(path).unwrap().starts_with(b"\x89PNG"));
        shop.settle();
        assert!(shop.has(&format!("Saved {name}")));
        assert_eq!(shop.count("Export this chart"), buttons);
    }
}

#[test]
fn a_chart_waits_while_something_is_over_it() {
    let mut shop = Shop::new("export-covered");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    shop.export_chart();
    let path = shop.save_chart(FileType::Png, "covered.png");
    // Another export opens over the chart.
    shop.ui.state_mut().workspace().export = Some(ExportView::new("orders".into()));
    shop.ui.run_steps(60);
    assert!(shot::answer(&shop.ui.ctx, || ColorImage::filled([1, 1], Color32::WHITE)).is_none());
    shop.ui.state_mut().workspace().export = None;
    shop.give_pixels();
    shop.settle();
    assert!(!path.with_extension("png.part").exists());
}

#[test]
fn the_charts_say_what_caused_a_change() {
    let mut shop = Shop::new("causes");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    assert!(shop.has(" of the rise in ") || shop.has(" of the fall in "), "no cause");
    assert!(shop.has("The top 20% of customers make "), "no share");
    if let Some(folder) = std::env::var_os("LOBSTER_PICTURES").map(PathBuf::from) {
        for i in 0..3 {
            shop.scroll(640.0);
            shop.ui.render().unwrap().save(folder.join(format!("charts-{i}.png"))).unwrap();
        }
    }
}

#[test]
#[ignore = "it changes docs/screenshots"]
fn take_screenshots() {
    let mut start = harness(App::new(None), Theme::Dark);
    start.run_steps(90);
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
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
    shop.click("Faster searches");
    shop.save_picture("index.png");
    shop.click("Done");
    shop.click("Rules");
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
    let sign = |by: &'static str, reason: Option<&'static str>, text: &'static str| {
        db.change(move |writer| {
            writer.sign(by, reason);
            writer.update("orders", 7, &[(status, Value::Str(text.into()))])
        })
        .unwrap();
    };
    sign("Maria", None, "pending");
    sign("invoice-agent", Some("the bank confirmed the payment"), "paid");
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
    let dir = std::env::temp_dir().join(format!("lobster-app-unlock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shop.lobster");
    let secret = lobster_core::Secret::new_password("correct horse battery").unwrap();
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
    if let Ok(path) = std::env::var("LOBSTER_PICTURE") {
        picture(&mut ui, false, Path::new(&path));
    }
    assert!(enter(&mut ui, "correct horse battery"));
    drop(ui);
    let _ = std::fs::remove_dir_all(dir);
}
