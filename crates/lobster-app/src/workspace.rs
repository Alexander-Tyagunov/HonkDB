//! An open database: the collections on the left, and one view next to them.

use std::path::{Path, PathBuf};

use eframe::egui::{
    Align, CentralPanel, Context, Frame, Layout, Margin, Panel, ScrollArea, Stroke, Ui,
};
use egui_phosphor::regular as icon;
use lobster_core::{Database, Snapshot};
use lobster_plot::Source;

use crate::add_field::AddField;
use crate::analyze::Analysis;
use crate::app::Action;
use crate::command::{Command, CommandMenu};
use crate::export::{ExportView, Outcome};
use crate::grid::with_separators;
use crate::help::{self, Help};
use crate::history::HistoryView;
use crate::import::Import;
use crate::indexes::Indexes;
use crate::plot::PlotView;
use crate::query::QueryView;
use crate::record::RecordPanel;
use crate::records::Records;
use crate::rename::Rename;
use crate::rules::Rules;
use crate::schema::{Answer, NewCollection};
use crate::share::{self, ShareView};
use crate::theme::{NIGHT, at_night, palette, title};
use crate::ui::{Look, button, caption, heading, icon_button, is_narrow, nav, tabs};
use crate::zones::Zones;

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
    Help,
}

impl View {
    /// Returns `true` for the views of one collection.
    fn is_collection(self) -> bool {
        matches!(self, Self::Records | Self::Charts | Self::Plot)
    }
}

impl Workspace {
    pub fn new(db: Database, path: &Path) -> Self {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let first =
            db.read().ok().and_then(|s| Some(s.catalog().collections.first()?.name.clone()));
        let view = if first.is_some() { View::Records } else { View::Import };
        Self {
            db,
            path: path.to_owned(),
            file_name,
            view,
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

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_encrypted(&self) -> bool {
        self.db.is_encrypted()
    }

    #[cfg(test)]
    pub fn database(&self) -> &Database {
        &self.db
    }

    #[cfg(test)]
    pub fn is_record_ready(&self) -> bool {
        self.record.as_ref().is_none_or(RecordPanel::is_ready)
    }

    /// Reads the data again after a change.
    pub fn reload(&mut self) {
        if let Some(records) = &mut self.records {
            records.reload();
        }
        self.analysis = None;
        if let Some(plot) = &mut self.plot {
            plot.reload();
        }
        self.query.reload_plot();
    }

    /// Goes to the place that a view asked for.
    pub fn go(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::ShowRecord { collection, id } => match &mut self.record {
                Some(panel) if panel.is_editing() => panel.warn_unsaved(),
                Some(panel) => panel.follow(collection, id),
                None => self.record = Some(RecordPanel::new(collection, id)),
            },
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
            Action::Export(query) => self.export = Some(ExportView::new(query)),
            Action::Share(picture) => self.share = Some(ShareView::new(*picture)),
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
            | Action::Panel
            | Action::Close
            | Action::Upgrade => {}
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Vec<Action> {
        let snapshot = match self.db.read() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                CentralPanel::default().show(ui, |ui| ui.label(error.to_string()));
                return Vec::new();
            }
        };
        let mut actions = Vec::new();
        self.open_dropped_file(ui);
        ui.painter().rect_filled(ui.max_rect(), 0.0, palette(ui).base);
        if let Some(command) = self.menu.show(ui.ctx(), snapshot.catalog()) {
            actions.extend(self.obey(command));
        }
        self.show_sidebar(ui, &snapshot, &mut actions);
        self.show_record(ui, &snapshot, &mut actions);
        let frame = Frame::new().inner_margin(Margin { left: 24, right: 24, top: 20, bottom: 20 });
        CentralPanel::default().frame(frame).show(ui, |ui| match self.view {
            View::Records | View::Charts | View::Plot => {
                self.show_collection(ui, &snapshot, &mut actions);
            }
            View::Query => actions.extend(self.query.show(ui, &self.db, &snapshot)),
            View::Import => actions.extend(self.import.show(ui, &self.db, &snapshot)),
            View::History => actions.extend(self.history.show(ui, &self.db, &snapshot)),
            View::Help => {
                let help = self.help.get_or_insert_default();
                actions.extend(help.show(ui, snapshot.catalog()));
            }
        });
        if let Some(dialog) = &mut self.new_collection {
            match dialog.show(ui, &self.db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.new_collection = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.new_collection = None;
                }
            }
        }
        if let Some(dialog) = &mut self.add_field {
            match dialog.show(ui, &self.db, &snapshot) {
                Answer::Open => {}
                Answer::Cancelled => self.add_field = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.add_field = None;
                }
            }
        }
        if let Some(dialog) = &mut self.rename {
            match dialog.show(ui, &self.db, &snapshot) {
                Answer::Open => {}
                Answer::Cancelled => self.rename = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.rename = None;
                }
            }
        }
        if let Some(dialog) = &mut self.history.delete {
            match dialog.show(ui, &self.db) {
                Answer::Open => {}
                Answer::Cancelled => self.history.delete = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    // The numbers of the open changes are gone too.
                    self.history = HistoryView::default();
                }
            }
        }
        if let Some(dialog) = &mut self.indexes {
            match dialog.show(ui, &self.db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.indexes = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.indexes = None;
                }
            }
        }
        if let Some(dialog) = &mut self.rules {
            match dialog.show(ui, &self.db, snapshot.catalog()) {
                Answer::Open => {}
                Answer::Cancelled => self.rules = None,
                Answer::Created(created) => {
                    actions.extend(created);
                    self.rules = None;
                }
            }
        }
        if let Some(dialog) = &mut self.zones {
            match dialog.show(ui, &self.db, snapshot.catalog()) {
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
            match dialog.show(ui) {
                share::Outcome::Open => {}
                share::Outcome::Closed => self.share = None,
                share::Outcome::Saved(message) => {
                    actions.push(Action::Saved(message));
                    self.share = None;
                }
            }
        }
        actions
    }

    fn open_dropped_file(&mut self, ui: &Ui) {
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if let Some(path) = dropped {
            self.import.open(ui.ctx(), &self.db, path);
            self.view = View::Import;
        }
    }

    fn obey(&mut self, command: Command) -> Option<Action> {
        match command {
            Command::Open(collection, view) => {
                self.select(collection);
                self.view = view;
            }
            Command::Go(View::Help) => self.open_help(help::section_for(self.view)),
            Command::Go(view) => self.view = view,
            Command::Query(text) => return Some(Action::Query(text)),
            Command::Cited(citation) => return Some(Action::Cited(citation)),
            Command::CitedQuery(query) => return Some(Action::CitedQuery(query)),
            Command::NewCollection => self.new_collection = Some(NewCollection::default()),
            Command::Panel => return self.open_panel(),
            Command::Close => return Some(Action::Close),
        }
        None
    }

    /// The panel closes the database here, so edits must be saved or discarded before.
    fn open_panel(&mut self) -> Option<Action> {
        match &mut self.record {
            Some(panel) if panel.is_editing() => {
                panel.warn_unsaved();
                None
            }
            _ => Some(Action::Panel),
        }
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

    fn show_sidebar(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        // The buttons of the window are at the top left on macOS.
        let top = if cfg!(target_os = "macos") { 44 } else { 20 };
        let margin = Margin { left: 12, right: 12, top, bottom: 14 };
        let panel = Panel::left("collections").default_size(236.0).size_range(190.0..=360.0);
        let panel =
            panel.show_separator_line(false).frame(Frame::new().fill(NIGHT).inner_margin(margin));
        panel.show(ui, |ui| {
            at_night(ui);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(title(&self.file_name, 15.0));
            });
            ui.add_space(12.0);
            let key = if cfg!(target_os = "macos") { "Cmd K" } else { "Ctrl K" };
            if nav(ui, icon::MAGNIFYING_GLASS, "Go to", key, false) {
                self.menu.open();
            }
            if nav(ui, icon::TERMINAL_WINDOW, "Ask a query", "", self.view == View::Query) {
                self.view = View::Query;
            }
            if nav(ui, icon::DOWNLOAD_SIMPLE, "Import a file", "", self.view == View::Import) {
                self.view = View::Import;
            }
            let is_history = self.view == View::History;
            if nav(ui, icon::CLOCK_COUNTER_CLOCKWISE, "History", "", is_history) {
                self.view = View::History;
            }
            if nav(ui, icon::QUESTION, "Help", "", self.view == View::Help)
                && self.view != View::Help
            {
                self.open_help(help::section_for(self.view));
            }
            if nav(ui, icon::BROWSER, "Open admin panel", "", false) {
                actions.extend(self.open_panel());
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                caption(ui, "Collections");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, icon::PLUS, "New collection").clicked() {
                        self.new_collection = Some(NewCollection::default());
                    }
                });
            });
            let is_old = self.db.is_old_format();
            let height = (ui.available_height() - if is_old { 118.0 } else { 82.0 }).max(60.0);
            ScrollArea::vertical().max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                self.show_collections(ui, snapshot);
            });
            let hint = "Writes the file again, so that it can have choices, rules and a history. \
                        The earlier file stays next to it, with the ending .before-upgrade.";
            if is_old
                && button(ui, icon::ARROW_FAT_UP, "Upgrade the file", Look::Main)
                    .on_hover_text(hint)
                    .clicked()
            {
                actions.push(Action::Upgrade);
            }
            let zone = snapshot.catalog().zone().map_or("", |zone| zone.name());
            if button(ui, icon::GLOBE, &format!("Time zone: {zone}"), Look::Ghost).clicked() {
                self.zones = Some(Zones::default());
            }
            if button(ui, icon::SIGN_OUT, "Close database", Look::Ghost).clicked() {
                actions.push(Action::Close);
            }
        });
    }

    fn show_collections(&mut self, ui: &mut Ui, snapshot: &Snapshot) {
        let collections = &snapshot.catalog().collections;
        let count = |c| snapshot.count(c).unwrap_or_default();
        for collection in collections {
            let count = count(collection);
            let shown = self.records.as_ref().map(|r| r.collection.as_str());
            let selected = shown == Some(collection.name.as_str()) && self.view.is_collection();
            let number = with_separators(&count.to_string());
            if nav(ui, icon::STACK, &collection.name, &number, selected) {
                self.select(collection.name.clone());
                if !self.view.is_collection() {
                    self.view = View::Records;
                }
            }
        }
    }

    fn show_record(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let p = palette(ui);
        let Some(panel) = &mut self.record else { return };
        // Red marks a record with changes that are not saved.
        let edge = if panel.is_editing() { p.cooked } else { p.line };
        let frame = Frame::new()
            .fill(p.raised.gamma_multiply(if p.is_dark { 0.8 } else { 0.95 }))
            .stroke(Stroke::new(if panel.is_editing() { 2.0 } else { 1.0 }, edge))
            .inner_margin(18);
        // The records keep room for their first fields.
        let most = (ui.available_width() - 330.0).clamp(260.0, 560.0);
        let side = Panel::right("record")
            .default_size(320.0)
            .show_separator_line(false)
            .size_range(260.0..=most);
        let answer = side.frame(frame).show(ui, |ui| panel.show(ui, &self.db, snapshot)).inner;
        actions.extend(answer.actions);
        if answer.close {
            self.record = None;
        }
    }

    fn show_collection(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let Some(records) = &mut self.records else {
            ui.label("Select a collection, or import a file.");
            return;
        };
        let narrow = is_narrow(ui);
        ui.horizontal(|ui| {
            heading(ui, &records.collection);
            ui.add_space(if narrow { 4.0 } else { 14.0 });
            let views = [
                (View::Records, icon::TABLE, "Records"),
                (View::Charts, icon::CHART_LINE_UP, "Charts"),
                (View::Plot, icon::CHART_PIE_SLICE, "Plot"),
            ];
            tabs(ui, "views", &views, &mut self.view);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Ok(schema) = snapshot.catalog().collection(&records.collection) else { return };
                let is_editing = self.record.as_ref().is_some_and(RecordPanel::is_editing);
                ui.add_enabled_ui(!is_editing, |ui| {
                    let add = if narrow {
                        icon_button(ui, icon::PLUS, "Add a record")
                    } else {
                        button(ui, icon::PLUS, "Add a record", Look::Main)
                    };
                    if add.clicked() {
                        self.record = Some(RecordPanel::add(schema, snapshot));
                    }
                });
                if icon_button(ui, icon::LIGHTNING, "Faster searches").clicked() {
                    self.indexes = Some(Indexes::new(records.collection.clone()));
                }
                if icon_button(ui, icon::TEXT_COLUMNS, "New field").clicked() {
                    self.add_field = Some(AddField::new(records.collection.clone()));
                }
                if icon_button(ui, icon::PENCIL_SIMPLE, "Rename").clicked() {
                    self.rename = Some(Rename::new(records.collection.clone()));
                }
                if icon_button(ui, icon::SHIELD_CHECK, "Rules").clicked() {
                    self.rules = Some(Rules::new(schema, snapshot.catalog()));
                }
            });
        });
        ui.add_space(10.0);
        let collection = &records.collection;
        match self.view {
            View::Charts => {
                if self.analysis.as_ref().is_none_or(|a| a.collection != *collection) {
                    let schema = snapshot.catalog().collection(collection).ok();
                    self.analysis = schema.map(|schema| Analysis::new(snapshot, schema));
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
    }
}
