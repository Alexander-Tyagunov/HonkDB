//! The start screen: open, create, or try the demo.

use std::path::{Path, PathBuf};

use eframe::egui::{
    Align, Align2, CornerRadius, FontId, Layout, Rect, RichText, Role, Sense, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use lobster_core::{DEFAULT_CACHE, Secret, StoreError};
use lobster_import::demo;

use crate::cloud::Place;
use crate::connect::{self, Connect};
use crate::data::Database;
use crate::mascot;
use crate::task::{Task, finished};
use crate::theme::{fade, icons, medium, palette, title};
use crate::ui::{HOVER, focus_ring, problem};
use crate::unlock::{Answer, Unlock};

type Opened = Result<(lobster_core::Database, PathBuf), Failure>;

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

#[derive(Default)]
pub struct Start {
    error: Option<String>,
    opening: Option<Task<Opened>>,
    /// The question for a password, and what to do after it.
    unlock: Option<(Unlock, Choice)>,
    /// The question for a database on another computer.
    pub connect: Option<Box<Connect>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Open,
    Create,
    /// A new database with a password or a key file.
    CreateEncrypted,
    Demo,
    Upgrade,
    /// A database on another computer.
    Connect,
}

impl Start {
    /// Asks for the token of a place again.
    pub fn connect_again(place: Place) -> Self {
        Self { connect: Some(Box::new(Connect::again(place))), ..Self::default() }
    }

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

    /// Returns the database when it is open. One on another computer has no path. `lobster` is the
    /// program that connects to it.
    pub fn show(&mut self, ui: &mut Ui, lobster: &Path) -> Option<(Database, PathBuf)> {
        let mut opened = None;
        if let Some(result) = finished(&mut self.opening) {
            match result {
                Ok((db, path)) => opened = Some((db.into(), path)),
                Err(Failure::Known(path, choice, error)) => self.failed(path, choice, &error),
                Err(Failure::Fault(text)) => self.error = Some(text.to_owned()),
            }
        }
        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, palette(ui).base);
        // The lobster and the actions stand in the middle of the window as one group.
        const GAP: f32 = 80.0;
        let left = 300.0;
        let right = (window.width() - left - GAP - 48.0).min(380.0);
        let group = Rect::from_center_size(window.center(), vec2(left + GAP + right, 340.0));
        let half = Rect::from_min_size(group.min, vec2(left, group.height()));
        let middle = Layout::top_down(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(half).layout(middle), show_name);
        let start = pos2(group.right() - right, group.top() + 20.0);
        let half = Rect::from_min_max(start, pos2(group.right(), window.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(half), |ui| {
            if let Some(connect) = &mut self.connect {
                match connect.show(ui, lobster) {
                    Some(connect::Answer::Open(cloud)) => {
                        opened = Some((Database::Cloud(cloud), PathBuf::new()));
                    }
                    Some(connect::Answer::Cancel) => self.connect = None,
                    None => {}
                }
                return;
            }
            self.show_choices(ui);
        });
        opened
    }

    fn show_choices(&mut self, ui: &mut Ui) {
        if self.unlock.is_some() {
            self.ask(ui);
            return;
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_enabled_ui(self.opening.is_none(), |ui| {
            for (choice, icon, name, more) in [
                (Choice::Open, icon::FOLDER_OPEN, "Open a database", "Choose a .lobster file"),
                (
                    Choice::Create,
                    icon::FILE_PLUS,
                    "Create a database",
                    "Start empty, or import a file later",
                ),
                (
                    Choice::CreateEncrypted,
                    icon::LOCK_KEY,
                    "Create an encrypted database",
                    "Only a password or a key file opens it",
                ),
                (
                    Choice::Demo,
                    icon::STOREFRONT,
                    "Create a demo shop",
                    "Sample customers, products and orders",
                ),
                (
                    Choice::Connect,
                    icon::CLOUD,
                    "Connect to a cloud database",
                    "Over SSH, to a computer with lobster serve",
                ),
            ] {
                // The program that connects needs macOS or Linux.
                if choice == Choice::Connect && !cfg!(unix) {
                    continue;
                }
                if show_choice(ui, icon, name, more, choice == Choice::Open) {
                    self.choose(ui, choice);
                }
            }
        });
        if self.opening.is_some() {
            ui.spinner();
        }
        if let Some(error) = &self.error {
            ui.add_space(12.0);
            problem(ui, error);
        }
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
            Choice::Connect => {
                self.error = None;
                self.connect = Some(Box::default());
                return;
            }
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

fn show_name(ui: &mut Ui) {
    mascot::show(ui, 230.0);
    ui.add_space(10.0);
    ui.label(title("LobsterDB", 30.0));
    let text = "Your data in one file. Link it, ask it questions, and see the answer.";
    ui.label(RichText::new(text).size(14.5).color(palette(ui).muted));
}

/// One thing to do, with a line that explains it. The main one has a plate and a red sign.
fn show_choice(ui: &mut Ui, icon: &str, name: &str, more: &str, is_main: bool) -> bool {
    let p = palette(ui);
    let size = vec2(ui.available_width(), 62.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let strength = if is_main { HOVER + 0.03 * hover } else { HOVER * hover };
    let radius = CornerRadius::same(10);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, p.ink.gamma_multiply(strength));
    let at = pos2(rect.left() + 26.0, rect.center().y);
    let ink = if is_main { p.press } else { p.muted };
    painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(20.0, icons()), ink);
    let left = rect.left() + 50.0;
    let font = FontId::new(14.5, medium());
    painter.text(pos2(left, rect.center().y - 1.0), Align2::LEFT_BOTTOM, name, font, p.ink);
    let font = FontId::proportional(13.0);
    painter.text(pos2(left, rect.center().y + 2.0), Align2::LEFT_TOP, more, font, p.muted);
    if response.has_focus() {
        focus_ring(painter, rect, radius, p);
    }
    response.clicked()
}

fn open(
    path: &Path,
    choice: Choice,
    secret: Option<&Secret>,
) -> lobster_core::Result<lobster_core::Database> {
    if matches!(choice, Choice::Upgrade) {
        lobster_core::Database::upgrade_as(path, secret)?;
    }
    if matches!(choice, Choice::Open | Choice::Upgrade) {
        return lobster_core::Database::open_as(path, secret, DEFAULT_CACHE);
    }
    let db = lobster_core::Database::create_with_history_as(path, secret)?;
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
