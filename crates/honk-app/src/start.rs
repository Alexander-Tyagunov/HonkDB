//! The start screen: open, create, or try the demo.

use std::path::{Path, PathBuf};

use eframe::egui::{
    Align, Align2, CornerRadius, FontId, Layout, Rect, RichText, Role, ScrollArea, Sense, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use honk_core::{DEFAULT_CACHE, Secret, StoreError};
use honk_import::demo;

use crate::cloud::Place;
use crate::connect::{self, Connect};
use crate::data::Database;
use crate::label::Label;
use crate::mascot;
use crate::task::{Task, finished};
use crate::theme::{fade, icons, medium, palette, title};
use crate::ui::{HOVER, Look, button, focus_ring, heading, problem};
use crate::unlock::{Answer, Unlock};
use crate::web_view::Programs;

type Opening = Result<(honk_core::Database, PathBuf), Failure>;

/// The work can make a file, or write one again.
const START_FAULT: &str = "An internal fault stopped this work, so a new or an upgraded file can be not complete. \
     Close the app, open it again, and look at the file before you use it.";

/// Why there is no open database.
enum Failure {
    Known(PathBuf, Choice, Box<honk_core::Error>),
    Fault(&'static str),
}

impl From<&'static str> for Failure {
    fn from(text: &'static str) -> Self {
        Self::Fault(text)
    }
}

/// What the page did.
pub enum Done {
    /// A database is open. One on another computer has no path, and can have a new name or color.
    Open(Database, PathBuf, Option<Label>),
    /// The person saved this connection and did not open it.
    Saved(Place, Label),
    /// The person selected these files.
    Files(Vec<PathBuf>),
}

#[derive(Default)]
pub struct Start {
    /// The page is about this file or address of the list, and not about a new one.
    one: Option<PathBuf>,
    error: Option<String>,
    opening: Option<Task<Opening>>,
    /// The question for a password, and what to do after it.
    unlock: Option<(Unlock, Choice)>,
    /// The question for a database on another computer.
    pub connect: Option<Box<Connect>>,
    /// The person wants the saved connections in the browser.
    pub wants_browser: bool,
    /// A problem that did not stop the work.
    pub notice: Option<String>,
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
    /// The start page of the Web view.
    Browser,
}

impl Start {
    /// Opens a connection that the app knows.
    pub fn connect_again(place: Place, label: Label) -> Self {
        Self::connect_with(Connect::again(place, label))
    }

    /// Shows a connection in its form.
    pub fn edit(place: Place, label: Label) -> Self {
        Self::connect_with(Connect::edit(place, label))
    }

    fn connect_with(connect: Connect) -> Self {
        Self { connect: Some(Box::new(connect)), ..Self::default() }
    }

    /// Shows why a file did not open.
    pub fn with_error(path: &Path, error: &honk_core::Error) -> Self {
        let mut start = Self { one: Some(path.to_owned()), ..Self::default() };
        start.failed(path.to_owned(), Choice::Open, error);
        start
    }

    /// Shows an error, or asks for the password when this is what is missing.
    fn failed(&mut self, path: PathBuf, choice: Choice, error: &honk_core::Error) {
        let hint = match error {
            honk_core::Error::Store(StoreError::Encrypted) => None,
            honk_core::Error::Store(StoreError::WrongKey) => Some(error.to_string()),
            _ => {
                self.error = Some(explain(&path, error));
                return;
            }
        };
        self.unlock = Some((Unlock::new(path, false, hint), choice));
    }

    /// Opens a file of the list.
    pub fn of_file(ui: &Ui, path: PathBuf) -> Self {
        let mut start = Self { one: Some(path.clone()), ..Self::default() };
        start.start(ui, path, Choice::Open, None);
        start
    }

    /// Writes a file again in the newest format, and then opens it.
    pub fn upgrade(ui: &Ui, path: PathBuf) -> Self {
        let mut start = Self { one: Some(path.clone()), ..Self::default() };
        start.start(ui, path, Choice::Upgrade, None);
        start
    }

    /// The person stopped, so there is nothing more to show.
    pub fn is_over(&self) -> bool {
        self.error.is_none()
            && self.opening.is_none()
            && self.unlock.is_none()
            && self.connect.is_none()
    }

    /// Takes the database when it is open, also while the window shows another one.
    pub fn poll(&mut self) -> Option<Done> {
        match finished(&mut self.opening)? {
            Ok((db, path)) => return Some(Done::Open(db.into(), path, None)),
            Err(Failure::Known(path, choice, error)) => self.failed(path, choice, &error),
            Err(Failure::Fault(text)) => self.error = Some(text.to_owned()),
        }
        None
    }

    /// `programs` has the program that connects to a database on another computer.
    pub fn show(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Done> {
        let mut done = self.poll();
        let window = ui.available_rect_before_wrap();
        ui.painter().rect_filled(window, 0.0, palette(ui).base);
        // The mascot and the actions stand in the middle of the window as one group.
        const GAP: f32 = 80.0;
        /// The size of the question for a cloud database, with a little space around it.
        const FORM: eframe::egui::Vec2 = vec2(520.0, 800.0);
        let left = 300.0;
        let right = (window.width() - left - GAP - 48.0).min(380.0);
        let group = Rect::from_center_size(window.center(), vec2(left + GAP + right, 340.0));
        let half = Rect::from_min_size(group.min, vec2(left, group.height()));
        let middle = Layout::top_down(Align::Center);
        // In a narrow window, the form needs the room of the mascot.
        let is_alone = self.connect.is_some() && window.width() < 1000.0;
        if !is_alone {
            ui.scope_builder(UiBuilder::new().max_rect(half).layout(middle), show_name);
        }
        let mut start = pos2(group.right() - right, group.top() + 20.0);
        if self.connect.is_some() {
            // The form is higher than the group. In a small window it begins higher, so that its buttons are visible.
            start.y = start.y.min(window.bottom() - FORM.y).max(window.top() + 16.0);
        }
        if is_alone {
            start.x = window.left() + ((window.width() - FORM.x) / 2.0).max(16.0);
        }
        let half = Rect::from_min_max(start, pos2(group.right(), window.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(half), |ui| {
            if let Some(connect) = &mut self.connect {
                // The form can be higher than a small window.
                let shown = ScrollArea::vertical().show(ui, |ui| connect.show(ui, programs));
                match shown.inner {
                    Some(connect::Answer::Open(cloud, label, notice)) => {
                        self.notice = notice;
                        done = Some(Done::Open(Database::Cloud(*cloud), PathBuf::new(), label));
                    }
                    Some(connect::Answer::Save(place, label)) => {
                        done = Some(Done::Saved(place, label));
                    }
                    Some(connect::Answer::Cancel) => self.connect = None,
                    None => {}
                }
                return;
            }
            if self.unlock.is_some() {
                self.ask(ui);
            } else if let Some(one) = self.one.clone() {
                self.show_one(ui, one);
            } else {
                done = self.show_choices(ui).map(Done::Files).or(done.take());
            }
        });
        done
    }

    /// The way to one file of the list, or why it did not open.
    fn show_one(&mut self, ui: &mut Ui, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        heading(ui, &name);
        ui.label(RichText::new(path.display().to_string()).color(palette(ui).muted));
        ui.add_space(10.0);
        if self.opening.is_some() {
            ui.spinner();
        }
        if let Some(error) = &self.error {
            problem(ui, error);
            ui.add_space(10.0);
            if button(ui, icon::ARROW_CLOCKWISE, "Try again", Look::Main).clicked() {
                self.start(ui, path, Choice::Open, None);
            }
        }
    }

    /// Returns the files that the person selected.
    fn show_choices(&mut self, ui: &mut Ui) -> Option<Vec<PathBuf>> {
        let mut files = None;
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_enabled_ui(self.opening.is_none(), |ui| {
            for (choice, icon, name, more) in [
                (
                    Choice::Open,
                    icon::FOLDER_OPEN,
                    "Open a database",
                    "Choose one or more .honk files",
                ),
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
                    "With its host, port and token, and SSH if necessary",
                ),
                (
                    Choice::Browser,
                    icon::BROWSER,
                    "Use HonkDB in the browser",
                    "The same saved connections, in the web interface",
                ),
            ] {
                if show_choice(ui, icon, name, more, choice == Choice::Open) {
                    files = self.choose(ui, choice);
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
        files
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

    fn choose(&mut self, ui: &Ui, choice: Choice) -> Option<Vec<PathBuf>> {
        let dialog = rfd::FileDialog::new().add_filter("HonkDB", &["honk"]);
        let path = match choice {
            Choice::Connect => {
                self.error = None;
                self.connect = Some(Box::default());
                return None;
            }
            Choice::Browser => {
                self.wants_browser = true;
                return None;
            }
            Choice::Open | Choice::Upgrade => {
                self.error = None;
                return dialog.pick_files();
            }
            Choice::Create | Choice::CreateEncrypted => {
                dialog.set_file_name("my-data.honk").save_file()
            }
            Choice::Demo => dialog.set_file_name("demo-shop.honk").save_file(),
        };
        match path {
            Some(path) if choice == Choice::CreateEncrypted => {
                self.error = None;
                self.unlock = Some((Unlock::new(path, true, None), choice));
            }
            Some(path) => self.start(ui, path, choice, None),
            None => {}
        }
        None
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
    ui.label(title("HonkDB", 30.0));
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
) -> honk_core::Result<honk_core::Database> {
    if matches!(choice, Choice::Upgrade) {
        honk_core::Database::upgrade_as(path, secret)?;
    }
    if matches!(choice, Choice::Open | Choice::Upgrade) {
        return honk_core::Database::open_as(path, secret, DEFAULT_CACHE);
    }
    let db = honk_core::Database::create_with_history_as(path, secret)?;
    db.change(|writer| writer.set_zone(crate::zones::local()))?;
    if matches!(choice, Choice::Demo) {
        demo::fill(&db)?;
    }
    Ok(db)
}

fn explain(path: &Path, error: &honk_core::Error) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match error {
        honk_core::Error::Store(StoreError::Locked) => format!(
            "{name} is busy: another program has it open. Close the honk shell, the MCP server \
             or the other window, and open it again."
        ),
        honk_core::Error::Store(StoreError::Io(e))
            // An error with its own text is about the copy that an upgrade keeps.
            if e.kind() == std::io::ErrorKind::AlreadyExists && e.get_ref().is_none() =>
        {
            format!("{name} exists already. Open it, or choose another name.")
        }
        other => format!("Cannot open {name}: {other}"),
    }
}
