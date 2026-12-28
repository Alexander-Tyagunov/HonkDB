//! The records of one collection in a table, with a filter and a sort.

use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    Align, FontId, Label, Layout, Margin, RichText, Role, Sense, TextEdit, Ui, WidgetInfo,
};
use egui_phosphor::regular as icon;
use honk_core::{Collection, ID, QueryOptions, Recall, Type, Value};
use honk_plot::name_field;

use crate::app::Action;
use crate::data::{Database, Snapshot};
use crate::grid::{self, Grid, with_separators};
use crate::notes::Spot;
use crate::task::{Task, finished};
use crate::theme::{icons, medium, note, palette};
use crate::ui::{Look, button, icon_button, problem};

/// What the table reads on another thread.
struct Read {
    ids: Vec<u64>,
    /// The database has more records than these.
    is_cut: bool,
    /// The number of notes about this collection and its records.
    notes: usize,
}

/// The name of the column with the signs.
const MARK: &str = "notes";
/// The time for the count of the notes of one record, on the thread of the window.
const COUNT_TIME: Duration = Duration::from_millis(8);
const NOTES_TIME: Duration = Duration::from_secs(5);

/// The table of one collection. It keeps only the ids and reads a record when a row is visible.
pub struct Records {
    pub collection: String,
    /// The condition of the `where` stage, or empty text.
    filter: String,
    /// The condition of the records that the table shows.
    applied: String,
    /// The field and `true` for the order from high to low.
    sort: Option<(String, bool)>,
    ids: Vec<u64>,
    /// There are more records than a server gives.
    is_cut: bool,
    /// The number of notes about this collection and its records.
    notes: usize,
    /// The number of notes about each record that was on the screen.
    noted: HashMap<u64, Option<u32>>,
    loading: Option<Task<Result<Read, String>>>,
    stale: bool,
    error: Option<String>,
}

impl Records {
    pub fn new(collection: String, filter: String) -> Self {
        Self {
            collection,
            applied: filter.trim().to_owned(),
            filter,
            sort: None,
            ids: Vec::new(),
            is_cut: false,
            notes: 0,
            noted: HashMap::new(),
            loading: None,
            stale: true,
            error: None,
        }
    }

    /// Uses the new name of the collection. The sort goes, because its field can have another name.
    pub fn rename(&mut self, now: String) {
        *self = Self::new(now, std::mem::take(&mut self.filter));
    }

    /// Reads the ids again, for example after a change.
    pub fn reload(&mut self) {
        self.stale = true;
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.stale && self.loading.is_none()
    }

    /// The query for the records in the table.
    fn query(&self) -> String {
        let mut query = self.collection.clone();
        if !self.filter.trim().is_empty() {
            query += &format!(" | where {}", self.filter.trim());
        }
        match &self.sort {
            Some((field, down)) if field == ID => {
                query += &format!(" | sort {}{ID}", if *down { "-" } else { "" });
            }
            Some((field, down)) => {
                query += &format!(" | sort {}{field}, {ID}", if *down { "-" } else { "" });
            }
            None => {}
        }
        query
    }

    fn load(&mut self, ui: &Ui, db: &Database) {
        if self.stale {
            self.stale = false;
            self.filter.trim().clone_into(&mut self.applied);
            let (db, query) = (db.clone(), format!("{} | select {ID}", self.query()));
            let collection = self.collection.clone();
            self.loading = Some(Task::start(ui.ctx(), move || read(&db, &query, &collection)));
        }
        match finished(&mut self.loading) {
            Some(Ok(Read { ids, is_cut, notes })) => {
                (self.ids, self.is_cut, self.notes) = (ids, is_cut, notes);
                self.noted.clear();
                self.error = None;
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    /// The condition, and next to it the number of records that match. Enter uses a new condition, and
    /// so does a click on another place.
    fn show_filter(&mut self, ui: &mut Ui, schema: &Collection) {
        let p = palette(ui);
        if !self.applied.is_empty() {
            if icon_button(ui, icon::X, "Show all records").clicked() {
                self.filter.clear();
                self.stale = true;
            }
            let count = with_separators(&self.ids.len().to_string());
            ui.label(note(format!("{count} match"), p));
        }
        let sign = RichText::new(icon::FUNNEL_SIMPLE).family(icons()).size(16.0).color(p.muted);
        let example = example_filter(&schema.fields);
        let mut hint = LayoutJob::default();
        for (text, font) in [
            ("Filter, for example ", FontId::proportional(13.5)),
            (example.as_str(), FontId::monospace(12.5)),
        ] {
            hint.append(text, 0.0, TextFormat::simple(font, p.muted));
        }
        let input = TextEdit::singleline(&mut self.filter)
            .font(FontId::monospace(12.5))
            .prefix(sign)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 7))
            .desired_width(f32::INFINITY);
        let response = ui.add(input);
        if response.lost_focus() && self.filter.trim() != self.applied {
            self.stale = true;
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        snapshot: &Snapshot,
        selected: Option<u64>,
    ) -> Vec<Action> {
        self.load(ui, db);
        let mut actions = Vec::new();
        let Ok(schema) = snapshot.catalog().collection(&self.collection) else { return actions };
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let export = icon_button(ui, icon::EXPORT, "Export");
                if export.on_hover_text("Excel, CSV or JSON").clicked() {
                    actions.push(Action::Export(self.query()));
                }
                if icon_button(ui, icon::TERMINAL_WINDOW, "Edit as query").clicked() {
                    actions.push(Action::Query(self.query()));
                }
                if self.notes > 0 {
                    let name = format!("Notes: {}", with_separators(&self.notes.to_string()));
                    let open = button(ui, icon::GRAPH, &name, Look::Ghost);
                    if open.on_hover_text("What agents know about this collection").clicked() {
                        let spot = Spot::Collection(self.collection.clone());
                        actions.push(Action::ShowKnowledge(spot));
                    }
                }
                self.show_filter(ui, schema);
            });
        });
        ui.add_space(4.0);
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        if self.is_cut {
            let count = with_separators(&self.ids.len().to_string());
            let text = format!("These are the first {count} records. Use a filter to see others.");
            ui.label(note(text, palette(ui)));
        }

        let id_type = Type::Int;
        let fields = schema.fields.iter().map(|f| (f.name.as_str(), &f.ty));
        let computed = snapshot.catalog().computed_columns(schema).unwrap_or_default();
        let fields = fields.chain(computed.iter().map(|c| (c.name.as_str(), &c.ty)));
        // The sign for notes comes after the id. It is not a field, so no query and no export has it.
        let marks = usize::from(self.notes > 0);
        let mark = std::iter::repeat_n((MARK, &id_type), marks);
        let columns: Vec<_> = std::iter::once((ID, &id_type)).chain(mark).chain(fields).collect();
        let grid = Grid {
            name: self.collection.clone(),
            columns: columns.clone(),
            rows: self.ids.len(),
            selected: selected.and_then(|id| self.ids.iter().position(|i| *i == id)),
            sorted: self.sort.as_ref().map(|(field, down)| (field.as_str(), *down)),
        };
        let main = name_field(schema).map(|field| field.name.as_str());
        let (noted, collection) = (&mut self.noted, &self.collection);
        let clicks = grid.show(ui, |ui, row, column| {
            let id = self.ids[row];
            let (name, ty) = columns[column];
            if marks > 0 && column == 1 {
                let count =
                    noted.entry(id).or_insert_with(|| count_notes(snapshot, collection, id));
                if show_mark(ui, *count) {
                    actions.push(Action::ShowNotes { collection: collection.clone(), id });
                }
                return;
            }
            // The name of the record leads. Its other texts and dates are quiet.
            if Some(name) == main {
                ui.style_mut().override_font_id = Some(FontId::new(13.5, medium()));
            } else if matches!(ty, Type::String | Type::Date | Type::Timestamp) || column == 0 {
                ui.visuals_mut().override_text_color = Some(palette(ui).muted);
            }
            if column == 0 {
                grid::cell(ui, snapshot, &Value::Int(id as i64), ty);
                return;
            }
            // A record can be gone when the ids are older than the snapshot.
            if let Some(i) = column.checked_sub(schema.fields.len() + 1 + marks) {
                let values = snapshot.computed_values(&self.collection, id).unwrap_or_default();
                if let Some(value) = values.get(i) {
                    grid::cell(ui, snapshot, value, ty);
                }
                return;
            }
            let Ok(Some(record)) = snapshot.get(&self.collection, id) else { return };
            match record.value(name) {
                Ok(value) => actions.extend(grid::cell(ui, snapshot, &value, ty)),
                Err(error) => {
                    problem(ui, &error.to_string());
                }
            }
        });
        if let Some(column) = clicks.header.filter(|column| marks == 0 || *column != 1) {
            let (name, ty) = columns[column];
            if ty.has_order() {
                self.sort = match self.sort.take() {
                    Some((field, false)) if field == name => Some((field, true)),
                    Some((field, true)) if field == name => None,
                    _ => Some((name.to_owned(), false)),
                };
                self.stale = true;
            }
        }
        if let Some(row) = clicks.row
            && let Some(id) = self.ids.get(row)
        {
            let collection = self.collection.clone();
            actions.push(Action::ShowRecord { collection, id: *id });
        }
        actions
    }
}

/// The number of notes about a record, or `None` when the count takes too long.
fn count_notes(snapshot: &Snapshot, collection: &str, id: u64) -> Option<u32> {
    let counts = snapshot.file()?.count_notes(collection, &[id], true, Some(COUNT_TIME)).ok()?;
    counts.first().copied()
}

/// The sign of a record with notes. Returns `true` after a click.
fn show_mark(ui: &mut Ui, count: Option<u32>) -> bool {
    let (number, name) = match count {
        Some(0) => return false,
        Some(1) => ("1".into(), "1 note about this record".into()),
        Some(count) => (count.to_string(), format!("{count} notes about this record")),
        None => ("many".into(), "Many notes about this record".to_owned()),
    };
    let p = palette(ui);
    let mut text = LayoutJob::default();
    let color = p.live;
    text.append(icon::GRAPH, 0.0, TextFormat::simple(FontId::new(14.0, icons()), color));
    text.append(&number, 5.0, TextFormat::simple(FontId::new(12.5, medium()), color));
    let response = ui.add(Label::new(text).selectable(false).sense(Sense::click()));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    response.on_hover_text(name).clicked()
}

fn read(db: &Database, query: &str, collection: &str) -> Result<Read, String> {
    let snapshot = db.read().map_err(|e| e.to_string())?;
    let about = Recall {
        about: Some(collection.into()),
        from_others: true,
        limit: Some(1),
        timeout: Some(NOTES_TIME),
        ..Recall::default()
    };
    // Without an answer, the table is as without notes.
    let found = snapshot.file().and_then(|file| file.recall(&about).ok());
    let notes = found.map_or(0, |found| found.notes.len() + found.more);
    let result = db.query(query, &QueryOptions::default()).map_err(|e| e.to_string())?;
    let id = |row: &Vec<Value<'_>>| match row.first() {
        Some(Value::Int(id)) => u64::try_from(*id).ok(),
        _ => None,
    };
    let ids = result.rows.iter().filter_map(id).collect();
    Ok(Read { ids, is_cut: result.stats.truncated, notes })
}

/// A condition that works for this collection.
fn example_filter(fields: &[honk_core::Field]) -> String {
    let example = fields.iter().find_map(|f| match f.ty {
        Type::Decimal | Type::Money(_) | Type::Int | Type::Float => {
            Some(format!("{} > 100", f.name))
        }
        Type::Date => Some(format!("{} >= today() - 30", f.name)),
        _ => None,
    });
    example.unwrap_or_else(|| "id > 100".into())
}
