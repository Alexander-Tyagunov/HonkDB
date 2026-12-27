//! The live views: all charts that other people can open as a web page, with their links and their state.
//! A person changes, stops and removes them here.
//!
//! For a file, this app makes the pages while it runs, see [`Board`]. `lobster-views` has all rules.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{Align, CollapsingHeader, Label, Layout, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Timestamp, Zone};
use lobster_plot::Source;
use lobster_views::{EVERY, Listed, Listing, State, origin};

use crate::app::Action;
use crate::cited::with_codes;
use crate::cloud::Lost;
use crate::data::{Database, Snapshot};
use crate::grid;
use crate::task::{Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, card, dialog, heading, icon_button, problem};
use crate::web_view::Programs;
use board::Board;
use end::End;
use form::{Outcome, ViewForm};
#[cfg(unix)]
use reader::Reader;

mod board;
mod end;
pub mod form;
#[cfg(unix)]
mod reader;

/// The time to the next look at the list, and the one while a view waits for its first numbers.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
const LOOK_SOON: Duration = Duration::from_secs(2);
const WIDTH: f32 = 560.0;

pub struct LiveViews {
    db: Database,
    #[cfg_attr(not(unix), expect(dead_code, reason = "only Unix has the views of a file"))]
    path: PathBuf,
    board: Option<Result<Board, String>>,
    listing: Option<Listing>,
    error: Option<String>,
    loading: Option<Task<Result<Listing, String>>>,
    /// The time of the next look. `None` looks at once.
    next: Option<f64>,
    dialog: Option<Dialog>,
    /// Why the browser shows no page.
    page_error: Option<String>,
    opening: Option<Task<Result<(), String>>>,
    #[cfg(unix)]
    running: Option<lobster_views::Running>,
    #[cfg(unix)]
    reader: Option<Reader>,
    #[cfg(unix)]
    starting: Option<Task<Result<Reader, String>>>,
}

/// A question about one view.
enum Dialog {
    Change(Box<ViewForm>),
    End(End),
}

/// Only this app can show the pages of a file, and only on Unix.
pub fn can_be(db: &Database) -> bool {
    cfg!(unix) || db.cloud().is_some()
}

/// The text with codes for the signs that nobody can see.
fn plain(text: &str) -> String {
    with_codes(text).unwrap_or_else(|| text.to_owned())
}

/// What a person must know after a change without an answer.
fn text_of(lost: Lost) -> String {
    let next = " Look at the list of live views before you try again.";
    lost.text + if lost.is_unknown { next } else { "" }
}

fn state(state: State) -> &'static str {
    match state {
        State::Shown => "Live",
        State::Waiting => "Waiting for its first numbers",
        State::Failed => "Readers see no numbers",
        State::Stopped => "Stopped",
        State::Over => "Over",
    }
}

/// The code for a page of a website. The browser permits only a new load of the page itself.
fn embedding(link: &str, title: &str) -> String {
    let title = title.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!(
        "<iframe src=\"{link}\" title=\"{title}\" sandbox=\"allow-scripts\" width=\"100%\" \
         height=\"680\"></iframe>"
    )
}

impl LiveViews {
    pub fn new(db: &Database, path: &Path) -> Self {
        let views = Self {
            db: db.clone(),
            path: path.to_owned(),
            board: None,
            listing: None,
            error: None,
            loading: None,
            next: None,
            dialog: None,
            page_error: None,
            opening: None,
            #[cfg(unix)]
            running: None,
            #[cfg(unix)]
            reader: None,
            #[cfg(unix)]
            starting: None,
        };
        #[cfg(unix)]
        let mut views = views;
        // Their pages are up to date from the start.
        #[cfg(unix)]
        if db.file().is_some() && lobster_views::has_views(path) {
            // The list shows the error.
            let _ = views.open();
        }
        views
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        let has_dialog = match &self.dialog {
            Some(Dialog::Change(form)) => form.is_ready(),
            Some(Dialog::End(end)) => end.is_ready(),
            None => true,
        };
        #[cfg(unix)]
        let has_reader = self.starting.is_none();
        #[cfg(not(unix))]
        let has_reader = true;
        let is_waiting = |view: &Listed| view.state == State::Waiting;
        let has_all = self.listing.as_ref().is_some_and(|all| !all.views.iter().any(is_waiting));
        has_dialog && has_reader && self.loading.is_none() && (has_all || self.error.is_some())
    }

    /// The views of the database. The first use for a file starts the work on its pages.
    fn open(&mut self) -> Result<Board, String> {
        if let Some(board) = &self.board {
            return board.clone();
        }
        let board = match &self.db {
            Database::Cloud(cloud) => Ok(Board::Cloud(cloud.clone())),
            #[cfg(unix)]
            Database::File(db) => Board::of_file(db, &self.path).map(|(board, running)| {
                self.running = Some(running);
                board
            }),
            #[cfg(not(unix))]
            Database::File(_) => Err("Live views do not work on Windows.".into()),
        };
        self.board.insert(board).clone()
    }

    /// The next frame reads the list again.
    pub fn reload(&mut self) {
        self.next = None;
    }

    /// Keeps the list up to date while a person looks at it.
    fn load(&mut self, ui: &Ui) -> Option<Board> {
        let board = match self.open() {
            Ok(board) => board,
            Err(error) => {
                self.error = Some(error);
                return None;
            }
        };
        let now = ui.input(|input| input.time);
        if let Some(result) = finished(&mut self.loading) {
            match result {
                Ok(listing) => (self.listing, self.error) = (Some(listing), None),
                Err(error) => self.error = Some(error),
            }
        }
        if self.loading.is_none() && self.next.is_none_or(|next| next <= now) {
            let views = self.listing.iter().flat_map(|listing| &listing.views);
            let is_waiting = views.into_iter().any(|view| view.state == State::Waiting);
            let pause = if is_waiting || self.next.is_none() { LOOK_SOON } else { LOOK_AGAIN };
            self.next = Some(now + pause.as_secs_f64());
            let own = board.clone();
            self.loading = Some(Task::start(ui.ctx(), move || own.list()));
        }
        if let Some(next) = self.next {
            ui.ctx().request_repaint_after(Duration::from_secs_f64((next - now).max(0.0)));
        }
        Some(board)
    }

    /// Shows the form for a new view in another window.
    pub fn show_new(&mut self, ui: &mut Ui, form: &mut ViewForm) -> Outcome {
        let board = self.load(ui);
        if let (Some(board), Some(listing)) = (board, &self.listing) {
            if let Some(reason) = why_not(listing) {
                ui.label(reason);
            } else {
                return form.show(ui, &board);
            }
        } else if let Some(error) = &self.error {
            problem(ui, error);
        } else {
            ui.spinner();
        }
        ui.add_space(12.0);
        if button(ui, "", "Close", Look::Ghost).clicked() { Outcome::Closed } else { Outcome::Open }
    }

    pub fn show(&mut self, ui: &mut Ui, snapshot: &Snapshot, programs: &Programs) -> Vec<Action> {
        let mut actions = Vec::new();
        let board = self.load(ui);
        ui.horizontal(|ui| {
            heading(ui, "Live views");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icon::ARROWS_CLOCKWISE, "Look again").clicked() {
                    self.reload();
                }
                if icon_button(ui, icon::QUESTION, "How other people reach them").clicked() {
                    actions.push(Action::Help("live-views"));
                }
            });
        });
        ui.label(note(
            "Charts that other people can open with a link, without an account. They never reach the \
             database, and your network decides who can open them.",
            palette(ui),
        ));
        ui.add_space(8.0);
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        let Some(listing) = self.listing.take() else {
            if self.error.is_none() {
                ui.spinner();
            }
            return actions;
        };
        let address = self.show_address(ui, &listing, programs);
        if let Some(error) = &self.page_error {
            problem(ui, error);
        }
        ui.add_space(8.0);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if listing.is_on && listing.views.is_empty() {
                ui.label("There are no live views yet.");
                let text = "Open a collection, make a chart under Plot, and select Export this \
                            chart and then Live view.";
                ui.label(note(text, palette(ui)));
            }
            for view in &listing.views {
                let link = address.as_ref().map(|address| format!("{address}/{}", view.id));
                ui.push_id(&view.id, |ui| {
                    card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        actions
                            .extend(self.show_view(ui, snapshot, view, link, &listing, programs));
                    });
                });
                ui.add_space(8.0);
            }
        });
        self.listing = Some(listing);
        if let Some(board) = board {
            self.show_dialog(ui, &board);
        }
        actions
    }

    /// Says where readers find the pages, and returns this address.
    fn show_address(
        &mut self,
        ui: &mut Ui,
        listing: &Listing,
        programs: &Programs,
    ) -> Option<String> {
        if let Some(reason) = why_not(listing) {
            ui.label(reason);
        }
        #[cfg(unix)]
        if self.db.file().is_some() {
            return self.show_reader(ui, programs);
        }
        let _ = programs;
        // The server can be another program, and the browser gets this address.
        let address = listing.address.as_deref().and_then(|address| origin(address).ok());
        if listing.is_on && address.is_none() {
            let text = "The database server does not know the address of the links. Its owner can \
                        tell it with the option --views-address.";
            ui.label(note(text, palette(ui)));
        }
        address
    }

    /// The switch for the port of a file. It is off until the person wants it.
    #[cfg(unix)]
    fn show_reader(&mut self, ui: &mut Ui, programs: &Programs) -> Option<String> {
        match finished(&mut self.starting) {
            Some(Ok(reader)) => self.reader = Some(reader),
            Some(Err(error)) => self.page_error = Some(error),
            None => {}
        }
        if self.reader.as_mut().is_some_and(|reader| !reader.is_running()) {
            self.reader = None;
            self.page_error = Some("The program that shows the live views ended.".into());
        }
        let p = palette(ui);
        if self.starting.is_some() {
            ui.spinner();
            return None;
        }
        let Some(reader) = &self.reader else {
            ui.label("Nobody can open the links now.");
            let text = "The database is a file on this computer. The app can show its live views to \
                        browsers of this computer while it is open.";
            ui.label(note(text, p));
            ui.add_space(4.0);
            if button(ui, icon::BROADCAST, "Show them on this computer", Look::Main).clicked() {
                self.page_error = None;
                let (lobster, folder) =
                    (programs.lobster.clone(), lobster_views::folder(&self.path));
                self.starting =
                    Some(Task::start(ui.ctx(), move || Reader::start(&lobster, &folder)));
            }
            return None;
        };
        let address = reader.address.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "Browsers of this computer can open them at {address} while this app is open."
            ));
            if button(ui, icon::STOP, "Stop showing them", Look::Quiet).clicked() {
                self.reader = None;
            }
        });
        Some(address)
    }

    fn show_view(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        view: &Listed,
        link: Option<String>,
        listing: &Listing,
        programs: &Programs,
    ) -> Option<Action> {
        let p = palette(ui);
        let mut action = None;
        let is_on = !matches!(view.state, State::Stopped | State::Over);
        ui.horizontal_wrapped(|ui| {
            ui.label(title(plain(&view.draft.title), 16.0));
            let color = match view.state {
                State::Shown => p.live,
                State::Failed => p.cooked,
                _ => p.muted,
            };
            ui.colored_label(color, state(view.state));
        });
        ui.label(note(facts(view, is_on, grid::zone(snapshot)), p));
        if let Some(message) = &view.message {
            problem(ui, &plain(message));
        }
        if view.new_names > 0 {
            let s = if view.new_names == 1 { "" } else { "s" };
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} new name{s} not shown yet.", view.new_names));
                if listing.can_publish && ui.link("Look at the names").clicked() {
                    self.change(view);
                }
            });
        }
        if let Some(link) = link.filter(|_| is_on) {
            self.show_link(ui, view, &link, programs);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let collection = &view.draft.collection;
            let source = Source::Collection(collection.clone());
            let plot = view.draft.plot.clone().plot(source);
            if snapshot.catalog().collection(collection).is_ok()
                && let Some(plot) = plot
                && button(ui, icon::CHART_BAR, "Open the chart", Look::Quiet).clicked()
            {
                action = Some(Action::Plot(Box::new(plot)));
            }
            if !listing.can_publish {
                return;
            }
            let text = if is_on { "Change" } else { "Publish again" };
            if button(ui, icon::PENCIL_SIMPLE, text, Look::Quiet).clicked() {
                self.change(view);
            }
            if is_on && button(ui, icon::STOP, "Stop", Look::Quiet).clicked() {
                self.dialog = Some(Dialog::End(End::new(view, true)));
            }
            if button(ui, icon::TRASH, "Remove", Look::Ghost).clicked() {
                self.dialog = Some(Dialog::End(End::new(view, false)));
            }
        });
        action
    }

    fn show_link(&mut self, ui: &mut Ui, view: &Listed, link: &str, programs: &Programs) {
        ui.add(Label::new(RichText::new(link).monospace()).wrap());
        ui.horizontal_wrapped(|ui| {
            if button(ui, icon::COPY, "Copy the link", Look::Quiet).clicked() {
                ui.ctx().copy_text(link.to_owned());
            }
            if button(ui, icon::BROWSER, "Open the page", Look::Quiet).clicked() {
                let (page, browser) = (PathBuf::from(link), programs.browser);
                self.page_error = None;
                self.opening = Some(Task::start(ui.ctx(), move || {
                    browser(&page).map_err(|error| format!("Cannot open the browser: {error}."))
                }));
            }
        });
        if let Some(Err(error)) = finished(&mut self.opening) {
            self.page_error = Some(error);
        }
        CollapsingHeader::new("Code for a website").show(ui, |ui| {
            if view.draft.website.is_none() {
                let text = "Select Change and write the address of the website first.";
                ui.label(note(text, palette(ui)));
                return;
            }
            let code = embedding(link, &view.draft.title);
            ui.add(Label::new(RichText::new(&code).monospace()).wrap());
            if button(ui, icon::COPY, "Copy the code", Look::Quiet).clicked() {
                ui.ctx().copy_text(code);
            }
        });
    }

    fn change(&mut self, view: &Listed) {
        let form = ViewForm::change(view.id.clone(), view.draft.clone());
        self.dialog = Some(Dialog::Change(Box::new(form)));
    }

    fn show_dialog(&mut self, ui: &Ui, board: &Board) {
        let Some(open) = &mut self.dialog else { return };
        let window = ui.ctx().content_rect().size();
        let shown = dialog(ui.ctx(), "live view").show(ui.ctx(), |ui| {
            ui.set_width(WIDTH.min(window.x - 80.0));
            match open {
                Dialog::Change(form) => {
                    ui.label(title("Publish a live view", 22.0));
                    form.show(ui, board)
                }
                Dialog::End(end) => end.show(ui, board),
            }
        });
        let is_ready = match open {
            Dialog::Change(form) => form.is_ready(),
            Dialog::End(end) => end.is_ready(),
        };
        // The dialog must not close while nobody knows how the change ends.
        if shown.inner != Outcome::Open || (shown.should_close() && is_ready) {
            self.dialog = None;
            self.reload();
        }
    }
}

/// What a person needs before they can publish, or `None` when all is there.
fn why_not(listing: &Listing) -> Option<&'static str> {
    if !listing.is_on {
        return Some(
            "This database server makes no live views. Its owner can switch them on with the option \
             --views.",
        );
    }
    (!listing.can_publish).then_some(
        "This token cannot publish. The owner can permit it on the computer of the database, with \
         lobster token publish.",
    )
}

/// The settings and the state in one line.
fn facts(view: &Listed, is_on: bool, zone: Zone) -> String {
    let draft = &view.draft;
    let every = EVERY.iter().find(|(minutes, _)| *minutes == draft.refresh_minutes);
    let made = view.made.as_ref().and_then(|made| made.parse::<Timestamp>().ok());
    let made = made.map(|made| zone.show(made).replacen('T', " ", 1).chars().take(16).collect());
    let end = view.last_day.as_ref().map_or("without an end".into(), |day| format!("until {day}"));
    let website = draft.website.as_ref().map(|website| format!("shown in {}", plain(website)));
    [
        every.map(|(_, text)| (*text).to_owned()),
        made.map(|made: String| format!("numbers from {made}")),
        is_on.then_some(end),
        view.by.as_ref().map(|by| format!("published by {}", plain(by))),
        website,
        draft.is_exact.then(|| "with the digits of the chart".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}
