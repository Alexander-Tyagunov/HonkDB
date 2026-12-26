//! The dialog that stops the history and deletes all of it. Nobody can undo this, so it asks for a yes first.

use eframe::egui::{Key, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{AFTER_PURGE, Database};

use crate::app::Action;
use crate::history::BY;
use crate::schema::Answer;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::title;
use crate::ui::{Look, button, dialog, problem};

const YES: &str = "I know that nobody can undo this";

#[derive(Default)]
pub struct DeleteHistory {
    is_sure: bool,
    running: Option<Task<Result<(), String>>>,
    error: Option<String>,
}

impl DeleteHistory {
    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.running.is_none()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database) -> Answer {
        match finished(&mut self.running) {
            Some(Ok(())) => {
                let message = format!("Deleted the complete history. {AFTER_PURGE}");
                return Answer::Created(vec![Action::Purged(message)]);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let mut answer = Answer::Open;
        let is_idle = self.running.is_none();
        dialog(ui.ctx(), "delete history").show(ui.ctx(), |ui| {
            ui.set_width(560.0);
            ui.label(title("Delete the complete history", 20.0));
            ui.add_space(8.0);
            ui.label("Your records stay as they are now. This goes away for ever:");
            ui.label("•  all earlier values, and who changed what and when");
            ui.label("•  deleted records, removed files and forgotten notes of agents");
            ui.add_space(8.0);
            ui.label(
                "You cannot take back an earlier change afterwards. The database also stops keeping \
                 new changes, until you select Keep a history.",
            );
            ui.add_space(8.0);
            ui.label(AFTER_PURGE);
            ui.add_space(8.0);
            ui.add_enabled_ui(is_idle, |ui| ui.checkbox(&mut self.is_sure, YES));
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if !is_idle {
                    ui.spinner();
                    ui.label("Deleting the history");
                    return;
                }
                let delete = ui.add_enabled_ui(self.is_sure, |ui| {
                    button(ui, icon::TRASH, "Delete the history for ever", Look::Main)
                });
                let hint = format!("First select: {YES}");
                if delete.inner.on_disabled_hover_text(hint).clicked() {
                    self.start(ui, db);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
            });
        });
        // The answer of the other thread must arrive, also when it is an error.
        if self.running.is_some() {
            return Answer::Open;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn start(&mut self, ui: &Ui, db: &Database) {
        let db = db.clone();
        self.error = None;
        let task = Task::start(ui.ctx(), move || {
            let result = db.change_alone(|writer| {
                writer.sign(BY, None);
                writer.set_history(None)
            });
            result.map_err(|e| e.to_string())
        });
        self.running = Some(task.on_fault(CHANGE_FAULT));
    }
}
