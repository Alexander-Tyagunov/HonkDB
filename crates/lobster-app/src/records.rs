//! The records of one collection in a table, with a filter and a sort.

use eframe::egui::{Key, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Database, ID, QueryOptions, Snapshot, Type, Value};

use crate::app::Action;
use crate::grid::{self, Grid, with_separators};
use crate::task::{Task, finished};
use crate::theme::{note, palette};
use crate::ui::{Look, button, icon_button, is_narrow, problem};

type Ids = Result<Vec<u64>, String>;

/// The table of one collection. It keeps only the ids and reads a record when a row is visible.
pub struct Records {
    pub collection: String,
    /// The condition of the `where` stage, or empty text.
    filter: String,
    /// The field and `true` for the order from high to low.
    sort: Option<(String, bool)>,
    ids: Vec<u64>,
    loading: Option<Task<Ids>>,
    stale: bool,
    error: Option<String>,
}

impl Records {
    pub fn new(collection: String, filter: String) -> Self {
        Self {
            collection,
            filter,
            sort: None,
            ids: Vec::new(),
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
            let (db, query) = (db.clone(), format!("{} | select {ID}", self.query()));
            self.loading = Some(Task::start(ui.ctx(), move || read_ids(&db, &query)));
        }
        match finished(&mut self.loading) {
            Some(Ok(ids)) => {
                self.ids = ids;
                self.error = None;
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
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
        let p = palette(ui);
        let Ok(schema) = snapshot.catalog().collection(&self.collection) else { return actions };
        ui.horizontal(|ui| {
            let narrow = is_narrow(ui);
            if !narrow {
                ui.label(note("Show where", p));
            }
            let hint = example_filter(&schema.fields);
            let input = TextEdit::singleline(&mut self.filter)
                .font(eframe::egui::TextStyle::Monospace)
                .hint_text(hint)
                .margin(eframe::egui::Margin::symmetric(12, 8))
                .desired_width(if narrow {
                    (ui.available_width() - 146.0).max(120.0)
                } else {
                    (ui.available_width() - 452.0).max(140.0)
                });
            let response = ui.add(input);
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let filter = if narrow {
                icon_button(ui, icon::FUNNEL, "Filter")
            } else {
                button(ui, icon::FUNNEL, "Filter", Look::Quiet)
            };
            if enter || filter.clicked() {
                self.stale = true;
            }
            // In a small window, an empty condition shows all.
            let can_clear = !narrow && !self.filter.is_empty();
            if can_clear && button(ui, "", "Show all", Look::Ghost).clicked() {
                self.filter.clear();
                self.stale = true;
            }
            let edit = if narrow {
                icon_button(ui, icon::TERMINAL_WINDOW, "Edit as query")
            } else {
                button(ui, icon::TERMINAL_WINDOW, "Edit as query", Look::Ghost)
            };
            if edit.clicked() {
                actions.push(Action::Query(self.query()));
            }
            let export = icon_button(ui, icon::EXPORT, "Export");
            if export.on_hover_text("Excel, CSV or JSON").clicked() {
                actions.push(Action::Export(self.query()));
            }
            if narrow {
                return;
            }
            let count = with_separators(&self.ids.len().to_string());
            ui.label(note(format!("{count} records"), p));
        });
        if let Some(error) = &self.error {
            problem(ui, error);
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
        let clicks = grid.show(ui, |ui, row, column| {
            let id = self.ids[row];
            let (name, ty) = columns[column];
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
    Ok(result.rows.iter().filter_map(id).collect())
}

/// A condition that works for this collection.
fn example_filter(fields: &[lobster_core::Field]) -> String {
    let example = fields.iter().find_map(|f| match f.ty {
        Type::Decimal | Type::Money(_) | Type::Int | Type::Float => {
            Some(format!("Try {} > 100", f.name))
        }
        Type::Date => Some(format!("Try {} >= today() - 30", f.name)),
        _ => None,
    });
    example.unwrap_or_else(|| "Try id > 100".into())
}
