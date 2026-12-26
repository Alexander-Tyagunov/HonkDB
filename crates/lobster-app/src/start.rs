//! The start screen: open, create, or try the demo.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use crate::mascot;
use eframe::egui::{CentralPanel, Frame, Margin, Rect, RichText, Ui, UiBuilder, pos2, vec2};
use egui_phosphor::regular as icon;
use lobster_core::{DEFAULT_CACHE, Database, Secret, StoreError};
use lobster_import::demo;

use crate::plates::{self, Plate};
use crate::relief;
use crate::task::{Task, finished};
use crate::theme::{palette, title};
use crate::ui::{Look, button, problem};
use crate::unlock::{Answer, Unlock};

type Opened = Result<(Database, PathBuf), Failure>;

/// The work can make a file, or write one again.
const START_FAULT: &str = "An internal fault stopped this work, so a new or an upgraded file can be not complete. \
     Close the app, open it again, and look at the file before you use it.";

/// Why there is no open database.
enum Failure {
    Known(PathBuf, Choice, Box<lobster_core::Error>),
    Fault(&'static str),
}

impl From<&'static str> for Failure {
    fn from(text: &'static str) -> Self {
        Self::Fault(text)
    }
}

/// A query on the demo shop, with the rows after each stage.
pub const EXAMPLE: [(&str, u64); 4] =
    [("orders", 31_500), ("where total > 100", 22_556), ("sort -total", 22_556), ("take 10", 10)];

#[derive(Default)]
pub struct Start {
    error: Option<String>,
    opening: Option<Task<Opened>>,
    /// The question for a password, and what to do after it.
    unlock: Option<(Unlock, Choice)>,
    /// The finished frames of the stage.
    stage: Arc<AtomicU32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Open,
    Create,
    /// A new database with a password or a key file.
    CreateEncrypted,
    Demo,
    Upgrade,
}

impl Start {
    /// Shows why a file did not open.
    pub fn with_error(path: &Path, error: &lobster_core::Error) -> Self {
        let mut start = Self::default();
        start.failed(path.to_owned(), Choice::Open, error);
        start
    }

    /// Shows an error, or asks for the password when this is what is missing.
    fn failed(&mut self, path: PathBuf, choice: Choice, error: &lobster_core::Error) {
        let hint = match error {
            lobster_core::Error::Store(StoreError::Encrypted) => None,
            lobster_core::Error::Store(StoreError::WrongKey) => Some(error.to_string()),
            _ => {
                self.error = Some(explain(&path, error));
                return;
            }
        };
        self.unlock = Some((Unlock::new(path, false, hint), choice));
    }

    /// Returns the database when it is open.
    pub fn show(&mut self, ui: &mut Ui) -> Option<(Database, PathBuf)> {
        let mut opened = None;
        if let Some(result) = finished(&mut self.opening) {
            match result {
                Ok(database) => opened = Some(database),
                Err(Failure::Known(path, choice, error)) => self.failed(path, choice, &error),
                Err(Failure::Fault(text)) => self.error = Some(text.to_owned()),
            }
        }
        let p = palette(ui);
        let frame = Frame::new().inner_margin(Margin::symmetric(72, 56));
        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, p.base);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            let floor = Rect::from_min_max(
                pos2(window.left(), window.top() + window.height() * 0.40),
                window.max,
            );
            relief::show_demo(ui, floor, &self.stage);
            // The lobster stands at the right when there is room for it.
            let full = ui.max_rect();
            let side = (full.width() * 0.34).min(full.height() * 0.62);
            if full.width() > 820.0 {
                let place = Rect::from_center_size(
                    pos2(full.right() - side * 0.5, full.top() + side * 0.5),
                    vec2(side, side),
                );
                mascot::show(&mut ui.new_child(UiBuilder::new().max_rect(place)), side);
                ui.set_max_width(full.width() - side - 24.0);
            }
            ui.add_space(full.height() * 0.05);
            ui.label(title("LobsterDB", 64.0));
            ui.add_space(4.0);
            let text = "Your data in one file. Link it, ask it questions, and see the answer.";
            ui.label(RichText::new(text).size(16.0).color(p.muted));
            ui.add_space(28.0);
            let example = EXAMPLE.map(|(text, rows)| Plate { text: text.into(), rows: Some(rows) });
            plates::show(ui, &example, Some(3));
            ui.add_space(32.0);
            if self.unlock.is_some() {
                self.ask(ui);
                return;
            }
            ui.add_enabled_ui(self.opening.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if button(ui, icon::FOLDER_OPEN, "Open a database", Look::Main).clicked() {
                        self.choose(ui, Choice::Open);
                    }
                    if button(ui, icon::FILE_PLUS, "Create a database", Look::Quiet).clicked() {
                        self.choose(ui, Choice::Create);
                    }
                    let text = "Create an encrypted database";
                    if button(ui, icon::LOCK_KEY, text, Look::Quiet).clicked() {
                        self.choose(ui, Choice::CreateEncrypted);
                    }
                    if button(ui, icon::STOREFRONT, "Create a demo shop", Look::Quiet).clicked() {
                        self.choose(ui, Choice::Demo);
                    }
                    if self.opening.is_some() {
                        ui.spinner();
                    }
                });
            });
            if let Some(error) = &self.error {
                ui.add_space(12.0);
                problem(ui, error);
            }
        });
        opened
    }

    fn ask(&mut self, ui: &mut Ui) {
        let Some((unlock, choice)) = &mut self.unlock else { return };
        let Some(answer) = unlock.show(ui) else { return };
        let (path, choice) = (unlock.path.clone(), *choice);
        self.unlock = None;
        if let Answer::Secret(secret) = answer {
            self.start(ui, path, choice, Some(*secret));
        }
    }

    fn choose(&mut self, ui: &Ui, choice: Choice) {
        let dialog = rfd::FileDialog::new().add_filter("LobsterDB", &["lobster"]);
        let path = match choice {
            Choice::Open | Choice::Upgrade => dialog.pick_file(),
            Choice::Create | Choice::CreateEncrypted => {
                dialog.set_file_name("my-data.lobster").save_file()
            }
            Choice::Demo => dialog.set_file_name("demo-shop.lobster").save_file(),
        };
        match path {
            Some(path) if choice == Choice::CreateEncrypted => {
                self.error = None;
                self.unlock = Some((Unlock::new(path, true, None), choice));
            }
            Some(path) => self.start(ui, path, choice, None),
            None => {}
        }
    }

    /// Opens a database that the app had open before.
    pub fn open(&mut self, ui: &Ui, path: PathBuf) {
        self.start(ui, path, Choice::Open, None);
    }

    /// Writes the database again in the newest format, and then opens it.
    pub fn upgrade(&mut self, ui: &Ui, path: PathBuf) {
        self.start(ui, path, Choice::Upgrade, None);
    }

    fn start(&mut self, ui: &Ui, path: PathBuf, choice: Choice, secret: Option<Secret>) {
        self.error = None;
        let task = Task::start(ui.ctx(), move || match open(&path, choice, secret.as_ref()) {
            Ok(db) => Ok((db, path)),
            Err(error) => Err(Failure::Known(path, choice, error.into())),
        });
        self.opening = Some(task.on_fault(START_FAULT));
    }
}

fn open(path: &Path, choice: Choice, secret: Option<&Secret>) -> lobster_core::Result<Database> {
    if matches!(choice, Choice::Upgrade) {
        Database::upgrade_as(path, secret)?;
    }
    if matches!(choice, Choice::Open | Choice::Upgrade) {
        return Database::open_as(path, secret, DEFAULT_CACHE);
    }
    let db = Database::create_with_history_as(path, secret)?;
    db.change(|writer| writer.set_zone(crate::zones::local()))?;
    if matches!(choice, Choice::Demo) {
        demo::fill(&db)?;
    }
    Ok(db)
}

fn explain(path: &Path, error: &lobster_core::Error) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match error {
        lobster_core::Error::Store(StoreError::Locked) => format!(
            "{name} is busy: another program has it open. Close the lobster shell, the MCP server \
             or the other window, and open it again."
        ),
        lobster_core::Error::Store(StoreError::Io(e))
            // An error with its own text is about the copy that an upgrade keeps.
            if e.kind() == std::io::ErrorKind::AlreadyExists && e.get_ref().is_none() =>
        {
            format!("{name} exists already. Open it, or choose another name.")
        }
        other => format!("Cannot open {name}: {other}"),
    }
}
