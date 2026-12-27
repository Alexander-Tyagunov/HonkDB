//! The window: the start screen or an open database.

use std::path::Path;

use eframe::egui::{Align2, Area, Context, Frame, Id, Order, RawInput, Ui, Vec2};
use lobster_plot::Plot;

use crate::cited::{Citation, CitedQuery};
use crate::cloud::Place;
use crate::share::{self, Picture};
use crate::shot;
use crate::start::Start;
use crate::task::{FILE_FAULT, Task, finished};
use crate::theme::{palette, shadow};
use crate::values::Values;
use crate::web_view::{Closed, Programs, WebView};
use crate::workspace::Workspace;

/// How long a message stays, in seconds.
const NOTICE_TIME: f64 = 4.0;
/// The time for a text about possible damage, or with steps that the person must do.
const WARNING_TIME: f64 = 30.0;
const NO_WEB_VIEW: &str = "The Web view cannot open an encrypted database yet. This comes later.";
const RECOVERED: &str = "One part of this file is damaged, and the app uses the copy. This is normal \
                         after a power cut. If there was none, the last change can be missing: check \
                         your disk.";

pub struct App {
    screen: Screen,
    /// A short message and the time when it goes away.
    notice: Option<(String, f64)>,
    /// A picture of a chart on its way to a file.
    saving: Option<Task<Result<String, String>>>,
    pub programs: Programs,
}

enum Screen {
    Start(Start),
    Open(Box<Workspace>),
    /// The Web view has the database.
    WebView(Box<WebView>),
}

/// What a view asks the window to do.
pub enum Action {
    /// Shows a record in the side panel.
    ShowRecord { collection: String, id: u64 },
    /// Shows the records of a collection that match a condition.
    Browse { collection: String, filter: String },
    /// Puts a query in the editor and runs it.
    Query(String),
    /// Shows the record of a citation in the side panel.
    Cited(Citation),
    /// Puts the query of a citation in the editor. Only the person runs it.
    CitedQuery(CitedQuery),
    /// Opens a section of the documents.
    Help(&'static str),
    /// Opens the Plot page of a collection with these settings.
    Plot(Box<Plot>),
    /// Opens the export of a collection or of a query.
    Export(String),
    /// The same for a query with its values and its time zone.
    ExportWith(String, Values),
    /// Opens the export of a chart.
    Share(Box<Picture>),
    /// A file with a chart is there. The data is as before.
    Saved(String),
    /// The collection, or a field of it, has another name. `now` is the name of the collection.
    Renamed { collection: String, now: String },
    /// The data changed, so all views must read it again.
    Changed(String),
    /// Like `Changed`, but the text has the steps after a purge and stays longer.
    Purged(String),
    /// Closes the database here, and opens the Web view for it.
    WebView,
    /// Closes the database.
    Close,
    /// Reads all data of a database on another computer again.
    Reload,
    /// Asks for the token again, after the connection to another computer ended.
    Reconnect(Place),
    /// Writes the file again in the newest format, and opens it.
    Upgrade,
}

impl App {
    /// Makes the app. It opens the database at `path` when there is one.
    pub fn new(path: Option<&Path>) -> Self {
        let mut app = Self {
            screen: Screen::Start(Start::default()),
            notice: None,
            saving: None,
            programs: Programs::default(),
        };
        if let Some(path) = path {
            app.screen = match lobster_core::Database::open(path) {
                Ok(db) => {
                    // The clock of the window starts at zero.
                    app.notice = db.is_recovered().then(|| (RECOVERED.into(), WARNING_TIME));
                    Screen::Open(Box::new(Workspace::new(db.into(), path)))
                }
                Err(error) => Screen::Start(Start::with_error(path, &error)),
            };
        }
        app
    }

    pub fn show(&mut self, ui: &mut Ui) {
        match &mut self.screen {
            Screen::Start(start) => {
                if let Some((db, path)) = start.show(ui, &self.programs.lobster) {
                    if db.file().is_some_and(lobster_core::Database::is_recovered) {
                        let until = ui.input(|i| i.time) + WARNING_TIME;
                        self.notice = Some((RECOVERED.into(), until));
                    }
                    self.screen = Screen::Open(Box::new(Workspace::new(db, &path)));
                }
            }
            Screen::Open(workspace) => {
                for action in workspace.show(ui, &self.programs) {
                    match action {
                        Action::Close => {
                            self.screen = Screen::Start(Start::default());
                            break;
                        }
                        Action::Reconnect(place) => {
                            self.screen = Screen::Start(Start::connect_again(place));
                            break;
                        }
                        Action::Reload => workspace.reload(),
                        Action::WebView if workspace.is_encrypted() => {
                            self.notice =
                                Some((NO_WEB_VIEW.into(), ui.input(|i| i.time) + NOTICE_TIME));
                        }
                        Action::WebView => {
                            let path = workspace.path().to_owned();
                            // This closes the database, because the Web view needs the file alone.
                            self.screen = Screen::Start(Start::default());
                            let web_view = WebView::start(ui, path, &self.programs);
                            self.screen = Screen::WebView(Box::new(web_view));
                            break;
                        }
                        Action::Upgrade => {
                            let path = workspace.path().to_owned();
                            // This closes the database, because an upgrade needs the file alone.
                            self.screen = Screen::Start(Start::default());
                            if let Screen::Start(start) = &mut self.screen {
                                start.upgrade(ui, path);
                            }
                            break;
                        }
                        Action::Changed(message) => {
                            let until = ui.input(|i| i.time) + NOTICE_TIME;
                            self.notice = Some((message, until));
                            workspace.reload();
                        }
                        Action::Saved(message) => {
                            self.notice = Some((message, ui.input(|i| i.time) + NOTICE_TIME));
                        }
                        Action::Purged(message) => {
                            let until = ui.input(|i| i.time) + WARNING_TIME;
                            self.notice = Some((message, until));
                            workspace.query.forget();
                            workspace.reload();
                        }
                        other => workspace.go(ui.ctx(), other),
                    }
                }
            }
            Screen::WebView(web_view) => {
                if let Some(Closed(message)) = web_view.show(ui) {
                    let until = ui.input(|i| i.time) + NOTICE_TIME;
                    self.notice = message.map(|message| (message, until));
                    let mut start = Start::default();
                    start.open(ui, web_view.path.clone());
                    self.screen = Screen::Start(start);
                }
            }
        }
        self.save_picture(ui);
        // A message could be in the picture of a chart.
        if !shot::is_on(ui.ctx()) {
            self.show_notice(ui);
        }
    }

    /// Writes the picture of a chart when the window gives it.
    fn save_picture(&mut self, ui: &Ui) {
        if let Some(taken) = shot::poll(ui.ctx()) {
            self.saving = Some(
                Task::start(ui.ctx(), move || {
                    let taken = taken?;
                    share::write(&taken.path, &taken.png()?)
                })
                .on_fault(FILE_FAULT),
            );
        }
        if let Some(result) = finished(&mut self.saving) {
            let message = result.unwrap_or_else(|error| error);
            self.notice = Some((message, ui.input(|i| i.time) + NOTICE_TIME));
        }
    }

    fn show_notice(&mut self, ui: &Ui) {
        let Some((message, until)) = &self.notice else { return };
        let left = until - ui.input(|i| i.time);
        if left <= 0.0 {
            self.notice = None;
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        let p = palette(ui);
        Area::new(Id::unique("notice"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -28.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.ink)
                    .corner_radius(12)
                    .shadow(shadow(p, 32))
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.colored_label(p.base, message);
                    });
            });
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        matches!(self.screen, Screen::Open(_))
    }

    #[cfg(all(test, unix))]
    pub fn web_view(&self) -> Option<&WebView> {
        match &self.screen {
            Screen::WebView(web_view) => Some(web_view),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn workspace(&mut self) -> &mut Workspace {
        match &mut self.screen {
            Screen::Open(workspace) => workspace,
            _ => panic!("no database is open"),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }

    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        shot::hold_input(ctx, input);
    }
}
