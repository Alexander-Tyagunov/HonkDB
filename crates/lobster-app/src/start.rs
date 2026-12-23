//! The start screen: open, create, or try the demo.

use std::path::{Path, PathBuf};

use eframe::egui::{Button, CentralPanel, Frame, Margin, Ui, Vec2};
use lobster_core::Database;
use lobster_import::demo;

use crate::plates::{self, Plate};
use crate::task::{Task, finished};
use crate::theme::{palette, title};

type Opened = Result<(Database, PathBuf), String>;

#[derive(Default)]
pub struct Start {
    error: Option<String>,
    opening: Option<Task<Opened>>,
}

#[derive(Clone, Copy)]
enum Choice {
    Open,
    Create,
    Demo,
}

impl Start {
    /// Shows why a file did not open.
    pub fn with_error(path: &Path, error: &lobster_core::Error) -> Self {
        Self { error: Some(explain(path, error)), opening: None }
    }

    /// Returns the database when it is open.
    pub fn show(&mut self, ui: &mut Ui) -> Option<(Database, PathBuf)> {
        let mut opened = None;
        if let Some(result) = finished(&mut self.opening) {
            match result {
                Ok(database) => opened = Some(database),
                Err(error) => self.error = Some(error),
            }
        }
        let p = palette(ui);
        let frame = Frame::new().fill(p.surface).inner_margin(Margin::symmetric(64, 56));
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.set_max_width(860.0);
            ui.add_space((ui.available_height() * 0.12).max(0.0));
            ui.label(title("LobsterDB", 52.0));
            ui.add_space(4.0);
            ui.label("Your data in one file. Link it, ask it questions, and see the answer.");
            ui.add_space(28.0);
            let example = [
                ("orders", 31_500),
                ("where total > 100", 28_214),
                ("sort -total", 28_214),
                ("take 10", 10),
            ];
            let example = example.map(|(text, rows)| Plate { text: text.into(), rows: Some(rows) });
            plates::show(ui, &example, Some(3));
            ui.add_space(32.0);
            ui.add_enabled_ui(self.opening.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    let size = Vec2::new(0.0, 40.0);
                    let open = title("Open a database", 15.0).color(p.on_color);
                    if ui.add(Button::new(open).fill(p.live).min_size(size)).clicked() {
                        self.choose(ui, Choice::Open);
                    }
                    if ui.add(Button::new("Create a database").min_size(size)).clicked() {
                        self.choose(ui, Choice::Create);
                    }
                    if ui.add(Button::new("Create a demo shop").min_size(size)).clicked() {
                        self.choose(ui, Choice::Demo);
                    }
                    if self.opening.is_some() {
                        ui.spinner();
                    }
                });
            });
            if let Some(error) = &self.error {
                ui.add_space(12.0);
                ui.colored_label(p.cooked, error);
            }
        });
        opened
    }

    fn choose(&mut self, ui: &Ui, choice: Choice) {
        let dialog = rfd::FileDialog::new().add_filter("LobsterDB", &["lobster"]);
        let path = match choice {
            Choice::Open => dialog.pick_file(),
            Choice::Create => dialog.set_file_name("my-data.lobster").save_file(),
            Choice::Demo => dialog.set_file_name("demo-shop.lobster").save_file(),
        };
        let Some(path) = path else { return };
        self.error = None;
        self.opening = Some(Task::start(ui.ctx(), move || {
            open(&path, choice).map(|db| (db, path.clone())).map_err(|e| explain(&path, &e))
        }));
    }
}

fn open(path: &Path, choice: Choice) -> lobster_core::Result<Database> {
    if matches!(choice, Choice::Open) {
        return Database::open(path);
    }
    let db = Database::create(path)?;
    if matches!(choice, Choice::Demo) {
        demo::fill(&db)?;
    }
    Ok(db)
}

fn explain(path: &Path, error: &lobster_core::Error) -> String {
    use lobster_core::StoreError;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match error {
        lobster_core::Error::Store(StoreError::Locked) => format!(
            "{name} is busy: another program has it open. Close the lobster shell, the MCP server \
             or the other window, and open it again."
        ),
        lobster_core::Error::Store(StoreError::Io(e))
            if e.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            format!("{name} exists already. Open it, or choose another name.")
        }
        other => format!("Cannot open {name}: {other}"),
    }
}
