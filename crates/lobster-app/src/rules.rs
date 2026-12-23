//! The dialog for the rules of an existing collection: required and unique fields, and checks.

use eframe::egui::{Grid, Id, Modal, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Check, Collection, Database, Type};

use crate::app::Action;
use crate::schema::{Answer, type_name};
use crate::task::{Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, icon_button};

pub struct Rules {
    collection: String,
    /// For each field: its name, `required` and `unique`.
    fields: Vec<(String, bool, bool)>,
    /// The condition and the message of each check.
    checks: Vec<(String, String)>,
    /// The rules are saved now, on another thread, which reads all records.
    running: Option<Task<Result<(), String>>>,
    error: Option<String>,
}

impl Rules {
    pub fn new(schema: &Collection) -> Self {
        let field = |f: &lobster_core::Field| (f.name.clone(), f.required, f.unique);
        let check = |c: &Check| (c.condition.clone(), c.message.clone().unwrap_or_default());
        Self {
            collection: schema.name.clone(),
            fields: schema.fields.iter().map(field).collect(),
            checks: schema.checks.iter().map(check).collect(),
            running: None,
            error: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.running.is_none()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, catalog: &Catalog) -> Answer {
        let Ok(schema) = catalog.collection(&self.collection) else { return Answer::Cancelled };
        match finished(&mut self.running) {
            Some(Ok(())) => {
                let message = format!("Saved the rules of {}", self.collection);
                return Answer::Created(vec![Action::Changed(message)]);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let mut answer = Answer::Open;
        let p = palette(ui);
        let is_running = self.running.is_some();
        let modal = Modal::new(Id::unique("rules")).show(ui.ctx(), |ui| {
            ui.set_width(620.0);
            ui.label(title(format!("Rules for {}", self.collection), 20.0));
            ui.label(note(
                "No one can save a record that breaks a rule, also not an agent or a program.",
                p,
            ));
            ui.add_space(8.0);
            ui.add_enabled_ui(!is_running, |ui| {
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    self.show_fields(ui, schema);
                    ui.add_space(12.0);
                    self.show_checks(ui);
                });
            });
            if let Some(error) = &self.error {
                ui.colored_label(p.cooked, error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if is_running {
                    ui.spinner();
                    ui.label("Reading the records");
                } else if button(ui, icon::CHECK, "Save rules", Look::Main).clicked() {
                    self.save(ui, db, schema);
                } else if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
            });
        });
        // The answer of the other thread must arrive, also when it is an error.
        if self.running.is_none() && modal.should_close() {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn show_fields(&mut self, ui: &mut Ui, schema: &Collection) {
        let p = palette(ui);
        let grid = Grid::new("field rules").num_columns(4).min_col_width(110.0);
        grid.spacing([18.0, 8.0]).show(ui, |ui| {
            for (field, (_, required, unique)) in schema.fields.iter().zip(&mut self.fields) {
                ui.label(&field.name);
                ui.label(note(type_name(&field.ty), p));
                ui.checkbox(required, "Required").on_hover_text("Each record must have a value");
                // An automatic number is always unique.
                let can_be_unique = field.auto.is_none() && field.ty != Type::Json;
                ui.add_enabled_ui(can_be_unique, |ui| {
                    ui.checkbox(unique, "Unique")
                        .on_hover_text("Two records cannot have the same value");
                });
                ui.end_row();
            }
        });
    }

    fn show_checks(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        ui.label("Checks");
        ui.label(note(
            "Each check must be true for each record. An empty field makes it false.",
            p,
        ));
        let mut removed = None;
        for (i, (condition, message)) in self.checks.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let text = TextEdit::singleline(condition).hint_text("total >= 0");
                ui.add(text.desired_width(220.0));
                let text = TextEdit::singleline(message).hint_text("The total cannot be negative");
                ui.add(text.desired_width(300.0));
                if icon_button(ui, icon::TRASH, "Remove this check").clicked() {
                    removed = Some(i);
                }
            });
        }
        if let Some(i) = removed {
            self.checks.remove(i);
        }
        if button(ui, icon::PLUS, "Add a check", Look::Quiet).clicked() {
            self.checks.push(<(String, String)>::default());
        }
    }

    fn save(&mut self, ui: &Ui, db: &Database, schema: &Collection) {
        let (db, collection) = (db.clone(), self.collection.clone());
        let mut fields = Vec::new();
        for (field, (_, required, unique)) in schema.fields.iter().zip(&self.fields) {
            if (field.required, field.unique) != (*required, *unique) {
                fields.push((field.name.clone(), *required, *unique, field.default.clone()));
            }
        }
        let text = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let check = |(condition, message): &(String, String)| {
            Some(Check { condition: text(condition)?, message: text(message) })
        };
        let checks: Vec<Check> = self.checks.iter().filter_map(check).collect();
        self.error = None;
        let work = move || {
            let mut writer = db.write()?;
            for (field, required, unique, default) in fields {
                writer.set_rules(&collection, &field, required, unique, default)?;
            }
            writer.set_checks(&collection, checks)?;
            writer.commit()
        };
        let task =
            Task::start(ui.ctx(), move || work().map_err(|e: lobster_core::Error| e.to_string()));
        self.running = Some(task);
    }
}
