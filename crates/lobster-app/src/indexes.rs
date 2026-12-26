//! The dialog that adds an index to a field of an existing collection.

use eframe::egui::{Grid, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Database};

use crate::app::Action;
use crate::history::BY;
use crate::schema::{Answer, type_name};
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, problem};

pub struct Indexes {
    collection: String,
    /// The field that gets an index now, on another thread.
    running: Option<(String, Task<Result<(), String>>)>,
    error: Option<String>,
}

impl Indexes {
    pub fn new(collection: String) -> Self {
        Self { collection, running: None, error: None }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.running.is_none()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, catalog: &Catalog) -> Answer {
        let Ok(schema) = catalog.collection(&self.collection) else { return Answer::Cancelled };
        if let Some(answer) = self.finish() {
            return answer;
        }
        let mut answer = Answer::Open;
        let p = palette(ui);
        let modal = dialog(ui.ctx(), "indexes").show(ui.ctx(), |ui| {
            ui.set_width(480.0);
            ui.label(title(format!("Faster searches in {}", self.collection), 20.0));
            ui.label(note(
                "An index makes filters, sorts and counts on a field fast. It makes the file \
                 larger and each change a little slower. You cannot remove an index yet.",
                p,
            ));
            ui.add_space(8.0);
            ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                let grid = Grid::new("index fields").num_columns(3).min_col_width(130.0);
                grid.spacing([18.0, 8.0]).show(ui, |ui| {
                    for field in &schema.fields {
                        ui.label(&field.name);
                        ui.label(note(type_name(&field.ty), p));
                        let running = self.running.as_ref().is_some_and(|r| r.0 == field.name);
                        if field.indexed {
                            ui.label(note("Has an index", p));
                        } else if !field.ty.can_have_index() {
                            let ty = type_name(&field.ty);
                            ui.label(note(format!("Not possible for {ty}"), p));
                        } else if running {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Adding the index");
                            });
                        } else {
                            ui.add_enabled_ui(self.running.is_none(), |ui| {
                                let text = format!("Index {}", field.name);
                                if button(ui, icon::LIGHTNING, &text, Look::Quiet).clicked() {
                                    self.start(ui, db, &field.name);
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(error) = &self.error {
                problem(ui, error);
            }
            ui.add_space(10.0);
            if button(ui, "", "Done", Look::Ghost).clicked() {
                answer = Answer::Cancelled;
            }
        });
        // The answer of the other thread must arrive, also when it is an error.
        if self.running.is_some() {
            return Answer::Open;
        }
        if modal.should_close() {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn start(&mut self, ui: &Ui, db: &Database, field: &str) {
        let (db, collection, name) = (db.clone(), self.collection.clone(), field.to_owned());
        self.error = None;
        let work = move || {
            let mut writer = db.write()?;
            writer.sign(BY, None);
            writer.create_index(&collection, &name)?;
            writer.commit()
        };
        let task =
            Task::start(ui.ctx(), move || work().map_err(|e: lobster_core::Error| e.to_string()));
        self.running = Some((field.to_owned(), task.on_fault(CHANGE_FAULT)));
    }

    fn finish(&mut self) -> Option<Answer> {
        let (field, task) = self.running.take()?;
        let mut slot = Some(task);
        match finished(&mut slot) {
            None => self.running = slot.map(|task| (field, task)),
            Some(Ok(())) => {
                let message = format!("{}.{field} has an index now", self.collection);
                return Some(Answer::Created(vec![Action::Changed(message)]));
            }
            Some(Err(error)) => self.error = Some(error),
        }
        None
    }
}
