//! An open database: the collections on the left, and one view next to them.

use std::path::Path;

use eframe::egui::{
    Button, CentralPanel, Context, CornerRadius, Frame, Margin, Panel, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use lobster_core::{Database, Snapshot};

use crate::analyze::Analysis;
use crate::app::Action;
use crate::grid::with_separators;
use crate::import::Import;
use crate::query::QueryView;
use crate::record::RecordPanel;
use crate::records::Records;
use crate::schema::{Answer, NewCollection};
use crate::theme::{palette, title};

pub struct Workspace {
    db: Database,
    file_name: String,
    pub view: View,
    pub records: Option<Records>,
    pub analysis: Option<Analysis>,
    pub query: QueryView,
    pub import: Import,
    record: Option<RecordPanel>,
    new_collection: Option<NewCollection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Records,
    Analyze,
    Query,
    Import,
}

impl Workspace {
    pub fn new(db: Database, path: &Path) -> Self {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let first =
            db.read().ok().and_then(|s| Some(s.catalog().collections.first()?.name.clone()));
        let view = if first.is_some() { View::Records } else { View::Import };
        Self {
            db,
            file_name,
            view,
            records: first.map(|name| Records::new(name, String::new())),
            analysis: None,
            query: QueryView::default(),
            import: Import::default(),
            record: None,
            new_collection: None,
        }
    }

    #[cfg(test)]
    pub fn database(&self) -> &Database {
        &self.db
    }

    /// Reads the data again after a change.
    pub fn reload(&mut self) {
        if let Some(records) = &mut self.records {
            records.reload();
        }
        self.analysis = None;
    }

    /// Goes to the place that a view asked for.
    pub fn go(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::ShowRecord { collection, id } => match &mut self.record {
                Some(panel) if panel.is_editing() => panel.warn_unsaved(),
                Some(panel) => panel.follow(collection, id),
                None => self.record = Some(RecordPanel::new(collection, id)),
            },
            Action::Browse { collection, filter } => {
                self.records = Some(Records::new(collection, filter));
                self.analysis = None;
                self.view = View::Records;
            }
            Action::Query(text) => {
                self.query.run(ctx, &self.db, text);
                self.view = View::Query;
            }
            // The app handles these.
            Action::Changed(_) | Action::Close => {}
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
        self.show_sidebar(ui, &snapshot, &mut actions);
        self.show_record(ui, &snapshot, &mut actions);
        let p = palette(ui);
        let frame = Frame::new().fill(p.surface).inner_margin(Margin::symmetric(22, 16));
        CentralPanel::default().frame(frame).show(ui, |ui| match self.view {
            View::Records | View::Analyze => self.show_collection(ui, &snapshot, &mut actions),
            View::Query => actions.extend(self.query.show(ui, &self.db, &snapshot)),
            View::Import => actions.extend(self.import.show(ui, &self.db, &snapshot)),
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
        actions
    }

    fn open_dropped_file(&mut self, ui: &Ui) {
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if let Some(path) = dropped {
            self.import.open(ui.ctx(), path);
            self.view = View::Import;
        }
    }

    fn show_sidebar(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let p = palette(ui);
        let frame = Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 16));
        let panel = Panel::left("collections").default_size(224.0).size_range(170.0..=360.0);
        panel.frame(frame).show(ui, |ui| {
            ui.label(title(&self.file_name, 17.0));
            ui.add_space(8.0);
            if entry(ui, "Ask a query", "", self.view == View::Query) {
                self.view = View::Query;
            }
            if entry(ui, "Import a file", "", self.view == View::Import) {
                self.view = View::Import;
            }
            ui.add_space(14.0);
            ui.colored_label(p.muted, "Collections");
            let below = 84.0;
            let height = (ui.available_height() - below).max(60.0);
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                let shown = self.records.as_ref().map(|r| r.collection.as_str());
                let mut chosen = None;
                for collection in &snapshot.catalog().collections {
                    let count = snapshot.count(collection).unwrap_or_default().to_string();
                    let selected = shown == Some(collection.name.as_str())
                        && matches!(self.view, View::Records | View::Analyze);
                    if entry(ui, &collection.name, &with_separators(&count), selected) {
                        chosen = Some(collection.name.clone());
                    }
                }
                if let Some(name) = chosen {
                    if shown != Some(name.as_str()) {
                        self.records = Some(Records::new(name, String::new()));
                        self.analysis = None;
                    }
                    if !matches!(self.view, View::Records | View::Analyze) {
                        self.view = View::Records;
                    }
                }
            });
            ui.add_space(6.0);
            if ui.button("New collection").clicked() {
                self.new_collection = Some(NewCollection::default());
            }
            if ui.button("Close database").clicked() {
                actions.push(Action::Close);
            }
        });
    }

    fn show_record(&mut self, ui: &mut Ui, snapshot: &Snapshot, actions: &mut Vec<Action>) {
        let p = palette(ui);
        let Some(panel) = &mut self.record else { return };
        // Red marks a record with changes that are not saved.
        let edge = if panel.is_editing() { p.cooked } else { p.line };
        let frame = Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(if panel.is_editing() { 2.0 } else { 1.0 }, edge))
            .inner_margin(18);
        let side = Panel::right("record").default_size(330.0).size_range(260.0..=560.0);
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
        let p = palette(ui);
        ui.horizontal(|ui| {
            ui.label(title(&records.collection, 26.0));
            ui.add_space(12.0);
            for (view, name) in [(View::Records, "Records"), (View::Analyze, "Analyze")] {
                ui.selectable_value(&mut self.view, view, name);
            }
            if let Ok(schema) = snapshot.catalog().collection(&records.collection) {
                let add = title("Add a record", 14.5).color(p.on_color);
                let is_editing = self.record.as_ref().is_some_and(RecordPanel::is_editing);
                if ui.add_enabled(!is_editing, Button::new(add).fill(p.live)).clicked() {
                    self.record = Some(RecordPanel::add(schema));
                }
            }
        });
        ui.add_space(6.0);
        if self.view == View::Records {
            let selected = self.record.as_ref().filter(|r| r.collection == records.collection);
            let selected = selected.and_then(|r| r.id);
            actions.extend(records.show(ui, &self.db, snapshot, selected));
        } else {
            let collection = &records.collection;
            let analysis = self.analysis.get_or_insert_with(|| Analysis::new(collection));
            actions.extend(analysis.show(ui, &self.db, snapshot));
        }
    }
}

/// One line of the sidebar: a name with a number at the right.
fn entry(ui: &mut Ui, name: &str, number: &str, selected: bool) -> bool {
    let p = palette(ui);
    let fill = if selected { p.live } else { p.panel };
    let ink = if selected { p.on_color } else { p.ink };
    let size = Vec2::new(ui.available_width(), 30.0);
    let mut button = Button::new(RichText::new(name).color(ink));
    if !number.is_empty() {
        let muted = if selected { p.on_color } else { p.muted };
        button = button.right_text(RichText::new(number).color(muted));
    }
    let button = button
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6))
        .sense(Sense::click())
        .min_size(size);
    ui.add(button).clicked()
}
