//! The window: the databases of the person, and one of them or the start screen.

use std::path::Path;

use eframe::egui::{
    Align2, Area, Context, Frame, Id, Order, OutputCommand, RawInput, ThemePreference, Ui, Vec2,
};
use honk_plot::Plot;

use crate::chosen;
use crate::cited::{Citation, CitedQuery};
use crate::cloud::Place;
use crate::data::Database;
use crate::entry::{self, Entry, Screen, absolute, known};
use crate::known::{Known, List};
use crate::label::{All, Label};
use crate::license::License;
use crate::notes::{NoteForm, Spot};
use crate::share::{self, Picture};
use crate::shot;
use crate::start::{Done, Start};
use crate::task::{FILE_FAULT, Task, finished};
use crate::theme::{palette, shadow};
use crate::tree::{self, Pick, Tree};
use crate::values::Values;
use crate::web_view::{Closed, Programs, StartPage, WebView};
use crate::workspace::Workspace;

mod label;

/// How long a message stays, in seconds.
const NOTICE_TIME: f64 = 4.0;
/// The time for a text about possible damage, or with steps that the person must do.
const WARNING_TIME: f64 = 30.0;
const NO_WEB_VIEW: &str = "The Web view cannot open an encrypted database yet. This comes later.";
const RECOVERED: &str = "One part of this file is damaged, and the app uses the copy. This is normal \
                         after a power cut. If there was none, the last change can be missing: check \
                         your disk.";

pub struct App {
    databases: Vec<Entry>,
    /// The place of the database that the window shows. `None` is the start screen.
    shown: Option<usize>,
    start: Start,
    list: List,
    /// The names and colors that are saved.
    labels: All,
    labelling: Option<label::Labelling>,
    /// The theme that is saved.
    theme: ThemePreference,
    last_key: u64,
    /// A short message and the time when it goes away.
    notice: Option<(String, f64)>,
    /// A picture of a chart on its way to a file.
    saving: Option<Task<Result<String, String>>>,
    /// A page of the web on its way to the browser.
    opening: Option<Task<Result<(), String>>>,
    /// The secrets of removed connections on their way out.
    forgetting: Vec<Option<Task<Result<(), String>>>>,
    /// The start page in the browser.
    start_page: StartPage,
    /// Until the person agrees, the window shows only this.
    pub license: Option<License>,
    pub programs: Programs,
}

/// What a view asks the window to do.
pub enum Action {
    /// Shows a record in the side panel.
    ShowRecord { collection: String, id: u64 },
    /// The same, at the notes about it.
    ShowNotes { collection: String, id: u64 },
    /// Goes to a place in the graph of the knowledge.
    ShowKnowledge(Spot),
    /// Opens the dialog for a note.
    WriteNote(Box<NoteForm>),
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
    /// Something in the list of all databases.
    Database(Pick),
    /// Closes the database here, and opens the Web view for it.
    WebView,
    /// Closes the database.
    Close,
    /// Reads all data of a database on another computer again.
    Reload,
    /// Connects again, after the connection to another computer ended.
    Reconnect(Box<Place>),
    /// Writes the file again in the newest format, and opens it.
    Upgrade,
}

impl App {
    /// Makes the app. It opens the database at `path` when there is one.
    pub fn new(path: Option<&Path>) -> Self {
        let mut app = Self {
            databases: Vec::new(),
            shown: None,
            start: Start::default(),
            list: List::default(),
            labels: All::new(),
            labelling: None,
            theme: ThemePreference::System,
            last_key: 0,
            notice: None,
            saving: None,
            opening: None,
            forgetting: Vec::new(),
            start_page: StartPage::default(),
            license: None,
            programs: Programs::default(),
        };
        if let Some(path) = path {
            let screen = match honk_core::Database::open(path) {
                Ok(db) => {
                    // The clock of the window starts at zero.
                    app.notice = db.is_recovered().then(|| (RECOVERED.into(), WARNING_TIME));
                    Screen::Open(Box::new(Workspace::new(db.into(), path)))
                }
                Err(error) => Screen::Opening(Box::new(Start::with_error(path, &error))),
            };
            app.add(Known::File(absolute(path)), screen);
        }
        app
    }

    /// Makes the app of this person, in the theme that they selected.
    pub fn of_user(ctx: &Context, path: Option<&Path>, list: List) -> Self {
        ctx.set_theme(chosen::theme(&list));
        Self::new(path).with_list(list)
    }

    /// Shows the databases of this list too, and keeps it up to date. None of them opens by itself: an open file
    /// is not free for other programs.
    pub fn with_list(mut self, list: List) -> Self {
        self.programs.list = list.clone();
        self.list = list;
        self.theme = chosen::theme(&self.list);
        match self.list.labels().read() {
            Ok(labels) => self.labels = labels,
            Err(error) => self.notice = Some((error, WARNING_TIME)),
        }
        let own = std::mem::take(&mut self.databases);
        match self.list.read() {
            Ok(all) => {
                for known in all {
                    self.add(known, Screen::Closed);
                }
            }
            Err(error) => self.notice = Some((error, WARNING_TIME)),
        }
        self.shown = None;
        for entry in own {
            let is_open = matches!(entry.screen, Screen::Open(_));
            let known = entry.known.clone();
            self.add(entry.known, entry.screen);
            if is_open && let Err(error) = self.list.add(&known) {
                self.notice = Some((error, WARNING_TIME));
            }
        }
        self
    }

    /// Shows this database. One that is in the list already keeps its place there.
    fn add(&mut self, known: Known, screen: Screen) {
        self.last_key += 1;
        let label = self.labels.get(&known.key()).cloned().unwrap_or_default();
        let entry = Entry { key: self.last_key, known, label, screen, is_expanded: true };
        let at = self.databases.iter().position(|one| one.known.is_same(&entry.known));
        let at = at.unwrap_or(self.databases.len());
        if at < self.databases.len() {
            self.databases[at] = entry;
        } else {
            self.databases.push(entry);
        }
        self.shown = Some(at);
    }

    /// Opens a file, or shows it when it is open.
    fn open_file(&mut self, ui: &Ui, path: &Path) {
        let known = Known::File(absolute(path));
        match self.databases.iter().position(|one| one.known.is_same(&known)) {
            Some(at) => self.show_database(ui, at),
            None => {
                let start = Start::of_file(ui, absolute(path));
                self.add(known, Screen::Opening(Box::new(start)));
            }
        }
    }

    /// Shows a database of the list, and opens it when it is closed.
    fn show_database(&mut self, ui: &Ui, at: usize) {
        let entry = &mut self.databases[at];
        if matches!(entry.screen, Screen::Closed) {
            entry.screen = Screen::Opening(Box::new(match &entry.known {
                Known::File(path) => Start::of_file(ui, path.clone()),
                Known::Cloud(place) => Start::connect_again(place.clone(), entry.label.clone()),
            }));
            entry.is_expanded = true;
        }
        self.shown = Some(at);
    }

    /// Saves another theme, so that the next start has it.
    fn keep_theme(&mut self, ui: &Ui) {
        let theme = ui.ctx().options(|options| options.theme_preference);
        if theme != self.theme {
            self.theme = theme;
            if let Err(error) = chosen::save(&self.list, theme) {
                self.tell(ui, error, WARNING_TIME);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(license) = &mut self.license {
            if license.show(ui) {
                self.license = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        self.keep_theme(ui);
        self.open_dropped(ui);
        self.follow(ui);
        self.follow_forgetting(ui);
        let tree = entry::tree(&self.databases, self.shown);
        if let Some(at) = self.shown {
            let entry = &mut self.databases[at];
            if let Screen::Open(workspace) = &mut entry.screen {
                let actions = workspace.show(ui, &self.programs, entry.key, &tree);
                let key = entry.key;
                for action in actions {
                    self.act(ui, action);
                    // The rest was about the database that was here before.
                    if self.shown.is_none_or(|at| self.databases[at].key != key) {
                        break;
                    }
                }
            } else {
                self.show_sidebar(ui, &tree);
                // The list can have changed the place.
                self.show_other(ui);
            }
        } else {
            if !tree.all.is_empty() {
                self.show_sidebar(ui, &tree);
            }
            if self.shown.is_none()
                && let Some(done) = self.start.show(ui, &self.programs)
            {
                let notice = std::mem::take(&mut self.start).notice;
                match done {
                    Done::Saved(place, label) => {
                        self.add(Known::Cloud(place.clone()), Screen::Closed);
                        if let Some(at) = self.shown {
                            self.saved(ui, at, place, &label);
                        }
                    }
                    Done::Open(db, path, label) => self.add_open(ui, db, &path, label),
                    Done::Files(paths) => {
                        for path in paths {
                            self.open_file(ui, &path);
                        }
                    }
                }
                if let Some(notice) = notice {
                    self.tell(ui, notice, WARNING_TIME);
                }
            }
        }
        self.show_labelling(ui);
        self.save_picture(ui);
        self.open_link(ui);
        // A message could be in the picture of a chart.
        if !shot::is_on(ui.ctx()) {
            self.show_notice(ui);
        }
    }

    /// Adds a database that is open. It takes the place of an earlier connection to the same one, but not
    /// the edits there that are not saved.
    fn add_open(&mut self, ui: &Ui, db: Database, path: &Path, label: Option<Label>) {
        let known = known(&db, path);
        if let Some(at) = self.databases.iter().position(|one| one.known.is_same(&known)) {
            self.close(at);
            if !matches!(self.databases[at].screen, Screen::Closed) {
                return;
            }
        }
        self.add(known, Screen::Closed);
        if let Some(at) = self.shown {
            self.opened(ui, at, db, path, label);
        }
    }

    fn show_sidebar(&mut self, ui: &mut Ui, tree: &Tree) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, palette(ui).window);
        if let Some(pick) = tree::sidebar(ui, |ui| tree.show(ui, 0.0, None)) {
            self.pick(ui, pick);
        }
    }

    /// The page of a database that is not open here.
    fn show_other(&mut self, ui: &mut Ui) {
        let Some(at) = self.shown else { return };
        let entry = &mut self.databases[at];
        let (mut done, mut closed) = (None, None);
        ui.push_id(entry.key, |ui| match &mut entry.screen {
            Screen::Opening(start) => done = start.show(ui, &self.programs),
            Screen::WebView(web_view) => closed = web_view.show(ui),
            Screen::Closed | Screen::Open(_) => {}
        });
        if let Some(closed) = closed {
            self.web_view_closed(ui, at, closed);
        } else if let Some(done) = done {
            let notice = match &mut self.databases[at].screen {
                Screen::Opening(start) => start.notice.take(),
                _ => None,
            };
            match done {
                Done::Open(db, path, label) => self.opened(ui, at, db, &path, label),
                Done::Saved(place, label) => self.saved(ui, at, place, &label),
                Done::Files(_) => {}
            }
            if let Some(notice) = notice {
                self.tell(ui, notice, WARNING_TIME);
            }
        } else if let Screen::Opening(start) = &self.databases[at].screen
            && start.is_over()
        {
            self.databases[at].screen = Screen::Closed;
            self.shown = None;
        }
    }

    /// Follows the work for the databases that the window does not show.
    fn follow(&mut self, ui: &Ui) {
        if std::mem::take(&mut self.start.wants_browser) {
            self.start_page.open(ui, &self.programs);
        }
        if let Some((text, is_error)) = self.start_page.poll(ui, &self.programs) {
            self.tell(ui, text, if is_error { WARNING_TIME } else { NOTICE_TIME });
        }
        for at in 0..self.databases.len() {
            match &mut self.databases[at].screen {
                Screen::Opening(start) => {
                    if let Some(Done::Open(db, path, label)) = start.poll() {
                        self.opened(ui, at, db, &path, label);
                    }
                }
                Screen::WebView(web_view) => {
                    if let Some(closed) = web_view.poll(ui) {
                        self.web_view_closed(ui, at, closed);
                    }
                }
                Screen::Closed | Screen::Open(_) => {}
            }
        }
    }

    /// `label` is there when the person gave another one with the address.
    fn opened(&mut self, ui: &Ui, at: usize, db: Database, path: &Path, label: Option<Label>) {
        if db.file().is_some_and(honk_core::Database::is_recovered) {
            self.tell(ui, RECOVERED, WARNING_TIME);
        }
        let known = known(&db, path);
        self.databases[at].screen = Screen::Open(Box::new(Workspace::new(db, path)));
        self.moved(ui, at, &known, label);
    }

    /// The person changed a connection, or made a new one, and did not open it.
    fn saved(&mut self, ui: &Ui, at: usize, place: Place, label: &Label) {
        self.databases[at].screen = Screen::Closed;
        self.moved(ui, at, &Known::Cloud(place), Some(label.clone()));
        self.shown = None;
        self.tell(ui, "Saved. Select it in the list to open it.", NOTICE_TIME);
    }

    /// Gives a database of the list another place, and saves it.
    fn moved(&mut self, ui: &Ui, at: usize, known: &Known, label: Option<Label>) {
        let entry = &mut self.databases[at];
        // The person can correct the address.
        let old = std::mem::replace(&mut entry.known, known.clone());
        let is_same = old.is_same(known);
        // The label goes with a corrected address. But a database that has one already keeps it: with the label of a
        // test, a person could change the wrong database.
        let own = self.labels.get(&known.key()).filter(|own| !own.is_empty());
        let label = label.or_else(|| match own {
            Some(own) => {
                entry.label.clone_from(own);
                None
            }
            None => (!is_same).then(|| entry.label.clone()),
        });
        let removed = if is_same { Ok(()) } else { self.list.remove(&old) };
        if let Err(error) = removed.and_then(|()| self.list.add(known)) {
            self.tell(ui, error, WARNING_TIME);
        }
        if !is_same {
            self.labels.remove(&old.key());
            self.forget_secrets(ui, &old);
        }
        if let Some(label) = label {
            self.set_label(ui, at, &label);
        } else if !is_same
            && let Err(error) =
                self.list.labels().save(&old, &Label::default(), || self.list.read())
        {
            self.tell(ui, error, WARNING_TIME);
        }
    }

    fn web_view_closed(&mut self, ui: &Ui, at: usize, Closed(message): Closed) {
        if let Some(message) = message {
            self.tell(ui, message, NOTICE_TIME);
        }
        let entry = &mut self.databases[at];
        if let Known::File(path) = &entry.known {
            entry.screen = Screen::Opening(Box::new(Start::of_file(ui, path.clone())));
        }
    }

    /// Does what a view of the shown database asks for. An earlier action can have closed it.
    fn act(&mut self, ui: &Ui, action: Action) {
        let Some(at) = self.shown else { return };
        let entry = &mut self.databases[at];
        let Screen::Open(workspace) = &mut entry.screen else { return };
        let path = workspace.path().to_owned();
        match action {
            Action::Database(pick) => self.pick(ui, pick),
            Action::Close => self.close(at),
            Action::Reconnect(place) => {
                entry.screen =
                    Screen::Opening(Box::new(Start::connect_again(*place, entry.label.clone())));
            }
            Action::Reload => workspace.reload(),
            Action::WebView if workspace.is_encrypted() => self.tell(ui, NO_WEB_VIEW, NOTICE_TIME),
            Action::WebView => {
                // This closes the database, because the Web view needs the file alone.
                entry.screen = Screen::Closed;
                entry.screen = Screen::WebView(Box::new(WebView::start(ui, path, &self.programs)));
            }
            Action::Upgrade => {
                // This closes the database, because an upgrade needs the file alone.
                entry.screen = Screen::Closed;
                entry.screen = Screen::Opening(Box::new(Start::upgrade(ui, path)));
            }
            Action::Changed(message) => {
                workspace.reload();
                self.tell(ui, message, NOTICE_TIME);
            }
            Action::Saved(message) => self.tell(ui, message, NOTICE_TIME),
            Action::Purged(message) => {
                workspace.query.forget();
                workspace.reload();
                self.tell(ui, message, WARNING_TIME);
            }
            other => workspace.go(ui.ctx(), other),
        }
    }

    fn pick(&mut self, ui: &Ui, pick: Pick) {
        ui.ctx().request_repaint();
        let key = match &pick {
            Pick::Add => {
                self.shown = None;
                return;
            }
            // Only the view of a database can do this.
            Pick::NewCollection => return,
            Pick::Show(key)
            | Pick::Expand(key)
            | Pick::Collection(key, _)
            | Pick::Close(key)
            | Pick::Label(key)
            | Pick::Edit(key)
            | Pick::Forget(key) => *key,
        };
        // It is gone when an earlier action of this frame removed it.
        let Some(at) = self.databases.iter().position(|one| one.key == key) else { return };
        match pick {
            Pick::Show(_) => self.show_database(ui, at),
            Pick::Expand(_) => {
                let entry = &mut self.databases[at];
                entry.is_expanded = !entry.is_expanded;
            }
            Pick::Collection(_, name) => {
                self.show_database(ui, at);
                if let Screen::Open(workspace) = &mut self.databases[at].screen {
                    workspace.open_collection(name);
                }
            }
            Pick::Close(_) => self.close(at),
            Pick::Label(_) => self.ask_label(at),
            Pick::Edit(_) => self.edit(at),
            Pick::Forget(_) => self.forget(ui, at),
            Pick::Add | Pick::NewCollection => {}
        }
    }

    /// Closes a database and takes it from the list. Its file stays.
    fn forget(&mut self, ui: &Ui, at: usize) {
        self.close(at);
        if !matches!(self.databases[at].screen, Screen::Closed) {
            return;
        }
        let entry = self.databases.remove(at);
        self.forget_secrets(ui, &entry.known);
        self.shown = match self.shown {
            Some(shown) if shown == at => None,
            Some(shown) if shown > at => Some(shown - 1),
            shown => shown,
        };
        let removed = self.list.remove(&entry.known).and_then(|()| {
            if self.labels.remove(&entry.known.key()).is_none() {
                return Ok(());
            }
            self.list.labels().save(&entry.known, &Label::default(), || self.list.read())
        });
        if let Err(error) = removed {
            self.tell(ui, error, WARNING_TIME);
        }
    }

    /// Removes the saved token and password of a connection.
    fn forget_secrets(&mut self, ui: &Ui, known: &Known) {
        if let Known::Cloud(place) = known {
            let (vault, list) = (self.programs.vault.clone(), self.list.clone());
            let place = place.clone();
            let task = Task::start(ui.ctx(), move || vault.remove(&place, &list));
            self.forgetting.push(Some(task));
        }
    }

    /// Says when the token of a removed connection is still there.
    fn follow_forgetting(&mut self, ui: &Ui) {
        let mut errors = Vec::new();
        self.forgetting.retain_mut(|task| {
            errors.extend(finished(task).and_then(Result::err));
            task.is_some()
        });
        for error in errors {
            self.tell(ui, error, WARNING_TIME);
        }
    }

    /// Shows a connection in its form. An open one closes first.
    fn edit(&mut self, at: usize) {
        self.close(at);
        let entry = &mut self.databases[at];
        if let (Known::Cloud(place), Screen::Closed) = (&entry.known, &entry.screen) {
            let start = Start::edit(place.clone(), entry.label.clone());
            entry.screen = Screen::Opening(Box::new(start));
            self.shown = Some(at);
        }
    }

    /// Closes a database, which stays in the list. One with edits that are not saved comes to the front.
    fn close(&mut self, at: usize) {
        match &mut self.databases[at].screen {
            Screen::Open(workspace) => {
                if !workspace.can_close() {
                    self.shown = Some(at);
                    return;
                }
            }
            // The Web view must stop first.
            Screen::WebView(_) => return,
            Screen::Closed | Screen::Opening(_) => {}
        }
        self.databases[at].screen = Screen::Closed;
        if self.shown == Some(at) {
            self.shown = self.open_near(at);
        }
    }

    /// The next open database after this place in the list, or else the last one before it.
    fn open_near(&self, at: usize) -> Option<usize> {
        let is_open = |at: &usize| matches!(self.databases[*at].screen, Screen::Open(_));
        (at + 1..self.databases.len()).find(is_open).or_else(|| (0..at).rev().find(is_open))
    }

    /// Opens the databases that the person drops on the window. The other files are for an import.
    fn open_dropped(&mut self, ui: &Ui) {
        let mut paths = Vec::new();
        ui.input_mut(|input| {
            input.raw.dropped_files.retain(|file| {
                let is_ours = file.path().extension().is_some_and(|end| end == "honk");
                if is_ours {
                    paths.push(file.path().to_owned());
                }
                !is_ours
            });
        });
        for path in paths {
            self.open_file(ui, &path);
        }
    }

    fn tell(&mut self, ui: &Ui, message: impl Into<String>, time: f64) {
        self.notice = Some((message.into(), ui.input(|i| i.time) + time));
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

    /// Opens the link that the person selected in a text. The browser gets only a page of the web.
    fn open_link(&mut self, ui: &Ui) {
        let mut link = None;
        ui.output_mut(|o| {
            o.commands.retain(|command| match command {
                OutputCommand::OpenUrl(open) => {
                    link = Some(open.url.clone());
                    false
                }
                _ => true,
            });
        });
        if let Some(link) = link.filter(|link| link.starts_with("https://")) {
            let browser = self.programs.browser;
            self.opening = Some(Task::start(ui.ctx(), move || {
                browser(Path::new(&link)).map_err(|e| format!("Cannot open the browser: {e}."))
            }));
        }
        if let Some(Err(error)) = finished(&mut self.opening) {
            self.tell(ui, error, NOTICE_TIME);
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
        self.shown.is_some_and(|at| matches!(self.databases[at].screen, Screen::Open(_)))
    }

    #[cfg(all(test, unix))]
    pub fn web_view(&self) -> Option<&WebView> {
        match &self.databases[self.shown?].screen {
            Screen::WebView(web_view) => Some(web_view),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn workspace(&mut self) -> &mut Workspace {
        let at = self.shown.expect("a database is shown");
        match &mut self.databases[at].screen {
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
