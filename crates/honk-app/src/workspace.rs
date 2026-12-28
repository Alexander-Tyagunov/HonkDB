//! An open database: the collections on the left, and one view next to them.

use std::path::{Path, PathBuf};

use eframe::egui::{
    Align, CentralPanel, Context, CornerRadius, Frame, Layout, Margin, Panel, Stroke, StrokeKind,
    Ui, UiBuilder, Vec2,
};
use egui_phosphor::regular as icon;

use honk_plot::Source;

use crate::add_field::AddField;
use crate::analyze::Analysis;
use crate::app::Action;
use crate::command::{Command, CommandMenu};
use crate::data::{Database, Snapshot};
use crate::export::{ExportView, Outcome};
use crate::grid::with_separators;
use crate::help::{self, Help};
use crate::history::HistoryView;
use crate::import::Import;
use crate::indexes::Indexes;
use crate::knowledge::Knowledge;
use crate::live::{self, LiveViews};
use crate::notes::NoteForm;
use crate::plot::PlotView;
use crate::query::QueryView;
use crate::record::{RecordPanel, UNSAVED};
use crate::records::Records;
use crate::rename::Rename;
use crate::rules::Rules;
use crate::schema::{Answer, NewCollection};
use crate::share::{self, ShareView};
use crate::theme::{note, palette, shadow};
use crate::tree::{Pick, Tree};
use crate::ui::{Look, button, heading, icon_button, is_narrow, menu, nav, problem, tabs};
use crate::values::Values;
use crate::web_view::Programs;
use crate::zones::Zones;

mod sidebar;

/// The space around the sheet with the content.
const EDGE: f32 = 8.0;

pub struct Workspace {
    db: Database,
    path: PathBuf,
    file_name: String,
    pub view: View,
    pub records: Option<Records>,
    pub analysis: Option<Analysis>,
    pub plot: Option<PlotView>,
    pub query: QueryView,
    pub import: Import,
    pub export: Option<ExportView>,
    pub share: Option<ShareView>,
    pub history: HistoryView,
    pub live: LiveViews,
    pub knowledge: Knowledge,
    note: Option<Box<NoteForm>>,
    /// The first use makes it.
    pub help: Option<Help>,
    record: Option<RecordPanel>,
    new_collection: Option<NewCollection>,
    pub add_field: Option<AddField>,
    pub rename: Option<Rename>,
    pub indexes: Option<Indexes>,
    pub rules: Option<Rules>,
    zones: Option<Zones>,
    menu: CommandMenu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Records,
    Charts,
    Plot,
    Query,
    Import,
    History,
    LiveViews,
    Knowledge,
    Help,
}

impl View {
    /// Returns `true` for the views of one collection.
    fn is_collection(self) -> bool {
        matches!(self, Self::Records | Self::Charts | Self::Plot)
    }
}

impl Workspace {
    /// `path` is empty for a database on another computer.
    pub fn new(db: Database, path: &Path) -> Self {
        let file_name = match &db {
            Database::File(_) => {
                path.file_name().unwrap_or_default().to_string_lossy().into_owned()
            }
            Database::Cloud(cloud) => cloud.place().host.clone(),
        };
        let first =
            db.read().ok().and_then(|s| Some(s.catalog().collections.first()?.name.clone()));
        let view =
            if first.is_some() || db.file().is_none() { View::Records } else { View::Import };
        Self {
            live: LiveViews::new(&db, path),
            db,
            path: path.to_owned(),
            file_name,
            view,
            knowledge: Knowledge::default(),
            note: None,
            records: first.map(|name| Records::new(name, String::new())),
            analysis: None,
            plot: None,
            menu: CommandMenu::default(),
            query: QueryView::default(),
            import: Import::default(),
            export: None,
            share: None,
            history: HistoryView::default(),
            help: None,
            record: None,
            new_collection: None,
            add_field: None,
            rename: None,
            indexes: None,
            zones: None,
            rules: None,
        }
    }

    /// The collections for the list of all databases, while the window shows another one.
    pub fn snapshot(&self) -> Option<Snapshot> {
        self.db.read().ok()
    }

    /// Shows the records of a collection.
    pub fn open_collection(&mut self, name: String) {
        self.select(name);
        if !self.view.is_collection() {
            self.view = View::Records;
        }
    }

    /// Returns `false` and says why when the person has edits that a close would drop.
    pub fn can_close(&mut self) -> bool {
        match &mut self.record {
            Some(panel) if panel.is_editing() => {
                panel.warn_unsaved();
                false
            }
            _ => true,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_encrypted(&self) -> bool {
        self.db.file().is_some_and(honk_core::Database::is_encrypted)
    }

    #[cfg(test)]
    pub fn database(&self) -> &honk_core::Database {
        self.db.file().expect("the test has a file open")
    }

    #[cfg(test)]
    pub fn db(&self) -> &Database {
        &self.db
    }

    /// Writes the open export to this file, without the question for its place.
    #[cfg(test)]
    pub fn export_to(&mut self, ctx: &Context, path: PathBuf) {
        self.export.as_mut().expect("an export is open").start(ctx, &self.db, path);
    }

    #[cfg(test)]
    pub fn is_editing(&self) -> bool {
        self.record.as_ref().is_some_and(RecordPanel::is_editing)
    }

    #[cfg(test)]
    pub fn is_record_ready(&self) -> bool {
        self.record.as_ref().is_none_or(RecordPanel::is_ready)
    }

    #[cfg(test)]
    pub fn is_note_ready(&self) -> bool {
        self.note.as_ref().is_none_or(|form| form.is_ready())
    }

    /// Reads the data again after a change.
    pub fn reload(&mut self) {
        if let Some(cloud) = self.db.cloud() {
            cloud.reload();
        }
        if let Some(records) = &mut self.records {
            records.reload();
        }
        self.analysis = None;
        if let Some(plot) = &mut self.plot {
            plot.reload();
        }
        self.query.reload_plot();
        self.knowledge.reload();
        if let Some(panel) = &mut self.record {
            panel.notes.reload();
        }
    }

    /// Goes to the place that a view asked for.
    pub fn go(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::ShowRecord { collection, id } => match &mut self.record {
                Some(panel) if panel.is_editing() => panel.warn_unsaved(),
                Some(panel) => panel.follow(collection, id),
                None => self.record = Some(RecordPanel::new(collection, id)),
            },
            Action::ShowNotes { collection, id } => {
                self.go(ctx, Action::ShowRecord { collection, id });
                if let Some(panel) = &mut self.record {
                    panel.notes.is_wanted = true;
                }
            }
            Action::ShowKnowledge(spot) => {
                self.knowledge.go(spot);
                // The graph shows the record itself, and it needs the room.
                self.record = self.record.take().filter(RecordPanel::is_editing);
                self.view = View::Knowledge;
            }
            Action::WriteNote(form) => self.note = Some(form),
            Action::Cited(citation) => match &mut self.record {
                Some(panel) if panel.is_editing() => panel.warn_unsaved(),
                Some(panel) => panel.follow_citation(citation),
                None => self.record = Some(RecordPanel::cited(citation)),
            },
            Action::CitedQuery(query) => {
                self.query = QueryView::cited(query);
                self.view = View::Query;
            }
            Action::Browse { collection, filter } => {
                self.records = Some(Records::new(collection, filter));
                self.view = View::Records;
            }
            Action::Query(text) => {
                self.query.run(ctx, &self.db, text);
                self.view = View::Query;
            }
            Action::Help(address) => self.open_help(address),
            Action::Plot(plot) => {
                self.plot = Some(PlotView::with(*plot));
                self.view = View::Plot;
            }
            Action::Export(query) => self.go(ctx, Action::ExportWith(query, Values::default())),
            Action::ExportWith(query, values) => {
                self.export = Some(ExportView::new(query, values));
            }
            Action::Share(picture) => {
                self.share = Some(ShareView::new(*picture, live::can_be(&self.db)));
            }
            Action::Renamed { collection, now } => {
                if let Some(panel) = &mut self.record {
                    panel.rename(&collection, &now);
                }
                if let Some(records) = &mut self.records
                    && records.collection == collection
                {
                    records.rename(now);
                }
                // Its settings have the old name.
                self.plot = None;
            }
            // The app handles these.
            Action::Changed(_)
            | Action::Saved(_)
            | Action::Purged(_)
            | Action::WebView
            | Action::Close
            | Action::Reload
            | Action::Reconnect(_)
            | Action::Database(_)
            | Action::Upgrade => {}
        }
    }

    /// `key` tells this database apart from the others of the window, and `databases` has all of them.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        programs: &Programs,
        key: u64,
        databases: &Tree,
    ) -> Vec<Action> {
        let snapshot = match self.db.look() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                CentralPanel::default().show(ui, |ui| ui.label(error.to_string()));
                return Vec::new();
            }
        };
        let mut actions = Vec::new();
        self.open_dropped_file(ui);
        ui.painter().rect_filled(ui.max_rect(), 0.0, palette(ui).window);
        let open = self.records.as_ref().filter(|_| self.view.is_collection());
        let open = open.map(|records| records.collection.as_str());
        if let Some(command) =
            self.menu.show(ui.ctx(), snapshot.catalog(), open, self.db.file().is_some(), databases)
        {
            actions.extend(self.obey(command, &snapshot));
        }
        self.show_sidebar(ui, &snapshot, databases, &mut actions);
        // Without the key, the text that an input can bring back would be the one of another database.
        ui.push_id(key, |ui| self.show_sheet(ui, &snapshot, programs, &mut actions));
        let file = self.db.file().zip(snapshot.file());
        if let (Some(dialog), Some(db)) = (&mut self.new_collection, self.db.file()) {
            match dialog.show(ui, db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.new_collection = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.new_collection = None;
                }
            }
        }
        if let (Some(dialog), Some((db, file))) = (&mut self.add_field, file) {
            match dialog.show(ui, db, file) {
                Answer::Open => {}
                Answer::Cancelled => self.add_field = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.add_field = None;
                }
            }
        }
        if let (Some(dialog), Some((db, _))) = (&mut self.note, file) {
            match dialog.show(ui, db, &snapshot) {
                Answer::Open => {}
                Answer::Cancelled => self.note = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.note = None;
                }
            }
        }
        if let (Some(dialog), Some((db, file))) = (&mut self.rename, file) {
            match dialog.show(ui, db, file) {
                Answer::Open => {}
                Answer::Cancelled => self.rename = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.rename = None;
                }
            }
        }
        if let (Some(dialog), Some(db)) = (&mut self.history.delete, self.db.file()) {
            match dialog.show(ui, db) {
                Answer::Open => {}
                Answer::Cancelled => self.history.delete = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    // The numbers of the open changes are gone too.
                    self.history = HistoryView::default();
                }
            }
        }
        if let (Some(dialog), Some(db)) = (&mut self.indexes, self.db.file()) {
            match dialog.show(ui, db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.indexes = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.indexes = None;
                }
            }
        }
        if let (Some(dialog), Some(db)) = (&mut self.rules, self.db.file()) {
            match dialog.show(ui, db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.rules = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.rules = None;
                }
            }
        }
        if let (Some(dialog), Some(db)) = (&mut self.zones, self.db.file()) {
            match dialog.show(ui, db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.zones = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.zones = None;
                }
            }
        }
        if let Some(dialog) = &mut self.export {
            match dialog.show(ui, &self.db) {
                Outcome::Open => {}
                Outcome::Closed => self.export = None,
                Outcome::Done(action) => {
                    actions.push(action);
                    self.export = None;
                }
            }
        }
        if let Some(dialog) = &mut self.share {
            match dialog.show(ui, &mut self.live) {
                share::Outcome::Open => {}
                share::Outcome::Closed => self.share = None,
                share::Outcome::Published => {
                    self.share = None;
                    self.open_live();
                }
                share::Outcome::Saved(message) => {
                    actions.push(Action::Saved(message));
                    self.share = None;
                }
            }
        }
        if let Some(cloud) = self.db.cloud() {
            cloud.end_frame();
        }
        actions
    }

    /// Says that the connection ended. The windows keep the data that they have.
    fn show_ended(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let Some((cloud, why)) = self.db.cloud().and_then(|cloud| Some((cloud, cloud.ended()?)))
        else {
            return;
        };
        problem(ui, &format!("There is no connection to {} now. {why}", self.file_name));
        let is_editing = self.record.as_ref().is_some_and(RecordPanel::is_editing);
        let text = if is_editing { "Drop my edits and connect again" } else { "Connect again" };
        if button(ui, icon::PLUGS, text, Look::Main).clicked() {
            actions.push(Action::Reconnect(cloud.place().clone()));
        }
        ui.add_space(8.0);
    }

    /// The content on one sheet, and the open record on the right side of it.
    fn show_sheet(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        programs: &Programs,
        actions: &mut Vec<Action>,
    ) {
        let p = palette(ui);
        let mut sheet = ui.available_rect_before_wrap();
        sheet.min.y += EDGE;
        sheet.max -= Vec2::splat(EDGE);
        let radius = CornerRadius::same(12);
        ui.painter().add(shadow(p, 12).as_shape(sheet, radius));
        ui.painter().rect_filled(sheet, radius, p.base);
        let edge = Stroke::new(0.5, p.ink.gamma_multiply(0.14));
        ui.painter().rect_stroke(sheet, radius, edge, StrokeKind::Outside);
        ui.scope_builder(UiBuilder::new().max_rect(sheet), |ui| {
            self.show_record(ui, snapshot, actions);
            let frame =
                Frame::new().inner_margin(Margin { left: 24, right: 24, top: 13, bottom: 12 });
            CentralPanel::default().frame(frame).show(ui, |ui| {
                self.show_ended(ui, actions);
                match self.view {
                    View::Records | View::Charts | View::Plot => {
                        self.show_collection(ui, snapshot, actions);
                    }
                    View::Query => actions.extend(self.query.show(ui, &self.db, snapshot)),
                    View::Import => {
                        if let Some((db, file)) = self.db.file().zip(snapshot.file()) {
                            actions.extend(self.import.show(ui, db, file));
                        }
                    }
                    View::History => actions.extend(self.history.show(ui, &self.db, snapshot)),
                    View::LiveViews => actions.extend(self.live.show(ui, snapshot, programs)),
                    View::Knowledge => {
                        actions.extend(self.knowledge.show(ui, &self.db, snapshot));
                    }
                    View::Help => {
                        let help = self.help.get_or_insert_default();
                        actions.extend(help.show(ui, snapshot.catalog()));
                    }
                }
            });
        });
    }

    fn open_dropped_file(&mut self, ui: &Ui) {
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if let (Some(path), Some(db)) = (dropped, self.db.file()) {
            self.import.open(ui.ctx(), db, path);
            self.view = View::Import;
        }
    }

    fn obey(&mut self, command: Command, snapshot: &Snapshot) -> Option<Action> {
        match command {
            Command::Open(collection, view) => {
                self.select(collection);
                self.view = view;
            }
            Command::Go(View::Help) => self.open_help(help::section_for(self.view)),
            Command::Go(View::LiveViews) => self.open_live(),
            Command::Go(view) => self.view = view,
            Command::Query(text) => return Some(Action::Query(text)),
            Command::Cited(citation) => return Some(Action::Cited(citation)),
            Command::CitedQuery(query) => return Some(Action::CitedQuery(query)),
            Command::NewCollection => self.new_collection = Some(NewCollection::default()),
            Command::Rules | Command::Rename | Command::NewField | Command::Indexes => {
                let name = self.records.as_ref()?.collection.clone();
                let schema = snapshot.catalog().collection(&name).ok()?;
                match command {
                    Command::Rules => self.rules = Some(Rules::new(schema, snapshot.catalog())),
                    Command::Rename => self.rename = Some(Rename::new(name)),
                    Command::NewField => self.add_field = Some(AddField::new(name)),
                    _ => self.indexes = Some(Indexes::new(name)),
                }
            }
            Command::Zone => self.zones = Some(Zones::default()),
            Command::WebView => return self.open_web_view(),
            Command::Close => return Some(Action::Close),
            Command::Database(key) => return Some(Action::Database(Pick::Show(key))),
            Command::AddDatabase => return Some(Action::Database(Pick::Add)),
        }
        None
    }

    /// The Web view closes the database here, so edits must be saved or discarded before.
    fn open_web_view(&mut self) -> Option<Action> {
        self.can_close().then_some(Action::WebView)
    }

    /// Reads the list again, because another program can change it.
    fn open_live(&mut self) {
        self.live.reload();
        self.view = View::LiveViews;
    }

    fn open_help(&mut self, address: &str) {
        self.help.get_or_insert_default().open(address);
        self.view = View::Help;
    }

    fn select(&mut self, collection: String) {
        if self.records.as_ref().is_none_or(|r| r.collection != collection) {
            self.records = Some(Records::new(collection, String::new()));
        }
    }

    fn show_record(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let p = palette(ui);
        let Some(panel) = &mut self.record else { return };
        let is_editing = panel.is_editing();
        let frame = Frame::new().inner_margin(Margin { left: 20, right: 18, top: 13, bottom: 12 });
        // The records keep room for their first fields.
        let most = (ui.available_width() - 370.0).clamp(260.0, 560.0);
        let side = Panel::right("record")
            .default_size(336.0)
            .show_separator_line(false)
            .size_range(260.0..=most);
        let shown = side.frame(frame).show(ui, |ui| panel.show(ui, &self.db, snapshot));
        // The line is strong next to changes that are not saved.
        let line = if is_editing { (2.0, p.cooked) } else { (1.0, p.line) };
        let area = shown.response.rect;
        ui.painter().vline(area.left(), area.y_range(), line);
        let answer = shown.inner;
        actions.extend(answer.actions);
        if answer.close {
            self.record = None;
        }
    }

    fn show_collection(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let Some(records) = &mut self.records else {
            ui.label(match &self.db {
                Database::File(_) => "Select a collection, or import a file.",
                Database::Cloud(_) => "Select a collection.",
            });
            return;
        };
        let narrow = is_narrow(ui);
        let mut command = None;
        ui.horizontal(|ui| {
            // The tabs and the buttons need this room.
            let room = ui.available_width() - 290.0;
            ui.scope(|ui| {
                ui.set_max_width(room.max(40.0));
                heading(ui, &records.collection);
            });
            let schema = snapshot.catalog().collection(&records.collection);
            if let Some(schema) = schema.as_ref().ok().filter(|_| !narrow)
                && let Ok(count) = snapshot.count(schema)
            {
                ui.label(note(with_separators(&count.to_string()), palette(ui)).size(14.0));
            }
            ui.add_space(if narrow { 0.0 } else { 12.0 });
            let views = [
                (View::Records, "", "Records"),
                (View::Charts, "", "Charts"),
                (View::Plot, "", "Plot"),
            ];
            tabs(ui, "views", &views, &mut self.view);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Ok(schema) = schema else { return };
                if !snapshot.can_write(&schema.name) {
                    return;
                }
                let is_editing = self.record.as_ref().is_some_and(RecordPanel::is_editing);
                ui.add_enabled_ui(!is_editing, |ui| {
                    let add = if narrow {
                        icon_button(ui, icon::PLUS, "Add record")
                    } else {
                        button(ui, "", "Add record", Look::Main)
                    };
                    let add = add.on_disabled_hover_text(UNSAVED);
                    if add.clicked() {
                        self.record = Some(RecordPanel::add(schema, snapshot));
                    }
                });
                if snapshot.file().is_none() {
                    return;
                }
                let more = icon_button(ui, icon::DOTS_THREE, "More for this collection");
                command = menu(&more, |ui| {
                    let mut chosen = None;
                    for (icon, name, command) in [
                        (icon::SHIELD_CHECK, "Rules", Command::Rules),
                        (icon::PENCIL_SIMPLE, "Rename", Command::Rename),
                        (icon::TEXT_COLUMNS, "New field", Command::NewField),
                        (icon::LIGHTNING, "Faster searches", Command::Indexes),
                    ] {
                        if nav(ui, icon, name, "", false) {
                            chosen = Some(command);
                        }
                    }
                    chosen
                });
            });
        });
        ui.add_space(8.0);
        let collection = &records.collection;
        match self.view {
            View::Charts => {
                if self.analysis.as_ref().is_none_or(|a| a.collection != *collection) {
                    let schema = snapshot.catalog().collection(collection).ok();
                    self.analysis = schema.map(Analysis::new);
                }
                let analysis = self.analysis.as_mut();
                actions.extend(analysis.and_then(|a| a.show(ui, &self.db, snapshot)));
            }
            View::Plot => {
                let source = Source::Collection(collection.clone());
                let plot = self.plot.take().filter(|plot| plot.is_of(&source));
                let plot = plot.unwrap_or_else(|| PlotView::of_collection(collection.clone()));
                actions.extend(self.plot.insert(plot).show(ui, &self.db, snapshot));
            }
            _ => {
                let selected = self.record.as_ref().filter(|r| r.collection == *collection);
                let selected = selected.and_then(|r| r.id);
                actions.extend(records.show(ui, &self.db, snapshot, selected));
            }
        }
        actions.extend(command.and_then(|command| self.obey(command, snapshot)));
    }
}
