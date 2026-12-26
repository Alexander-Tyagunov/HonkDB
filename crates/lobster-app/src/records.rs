//! The records of one collection in a table, with a filter and a sort.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Align, FontId, Layout, Margin, RichText, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, ID, QueryOptions, Type, Value};
use lobster_plot::name_field;

use crate::app::Action;
use crate::data::{Database, Snapshot};
use crate::grid::{self, Grid, with_separators};
use crate::task::{Task, finished};
use crate::theme::{icons, medium, note, palette};
use crate::ui::{icon_button, problem};

/// The ids, and `true` when the database has more.
type Ids = Result<(Vec<u64>, bool), String>;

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
    loading: Option<Task<Ids>>,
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
            self.loading = Some(Task::start(ui.ctx(), move || read_ids(&db, &query)));
        }
        match finished(&mut self.loading) {
            Some(Ok((ids, is_cut))) => {
                (self.ids, self.is_cut) = (ids, is_cut);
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
        let columns: Vec<_> = std::iter::once((ID, &id_type)).chain(fields).collect();
        let grid = Grid {
            name: self.collection.clone(),
            columns: columns.clone(),
            rows: self.ids.len(),
            selected: selected.and_then(|id| self.ids.iter().position(|i| *i == id)),
            sorted: self.sort.as_ref().map(|(field, down)| (field.as_str(), *down)),
        };
        let main = name_field(schema).map(|field| field.name.as_str());
        let clicks = grid.show(ui, |ui, row, column| {
            let id = self.ids[row];
            let (name, ty) = columns[column];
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
            if let Some(i) = column.checked_sub(schema.fields.len() + 1) {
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
        if let Some(column) = clicks.header {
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

fn read_ids(db: &Database, query: &str) -> Ids {
    let result = db.query(query, &QueryOptions::default()).map_err(|e| e.to_string())?;
    let id = |row: &Vec<Value<'_>>| match row.first() {
        Some(Value::Int(id)) => u64::try_from(*id).ok(),
        _ => None,
    };
    Ok((result.rows.iter().filter_map(id).collect(), result.stats.truncated))
}

/// A condition that works for this collection.
fn example_filter(fields: &[lobster_core::Field]) -> String {
    let example = fields.iter().find_map(|f| match f.ty {
        Type::Decimal | Type::Money(_) | Type::Int | Type::Float => {
            Some(format!("{} > 100", f.name))
        }
        Type::Date => Some(format!("{} >= today() - 30", f.name)),
        _ => None,
    });
    example.unwrap_or_else(|| "id > 100".into())
}
