//! The question before a live view stops or goes away.

use eframe::egui::Ui;
use lobster_views::{Act, Id, Listed};

use super::board::Board;
use super::form::Outcome;
use super::{plain, text_of};
use crate::cloud::Lost;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, problem};

/// The person stops or removes a view.
pub struct End {
    id: Id,
    title: String,
    is_stop: bool,
    running: Option<Task<Result<Id, Lost>>>,
    error: Option<String>,
}

impl End {
    pub fn new(view: &Listed, is_stop: bool) -> Self {
        let (id, title) = (view.id.clone(), plain(&view.draft.title));
        Self { id, title, is_stop, running: None, error: None }
    }

    pub fn is_ready(&self) -> bool {
        self.running.is_none()
    }

    pub fn show(&mut self, ui: &mut Ui, board: &Board) -> Outcome {
        match finished(&mut self.running) {
            Some(Ok(_)) => return Outcome::Done,
            Some(Err(lost)) => self.error = Some(text_of(lost)),
            None => {}
        }
        let (question, text, next) = if self.is_stop {
            ("Stop this live view?", "Stop it", "You can publish it again with the same link.")
        } else {
            ("Remove this live view?", "Remove it", "Its link never works again.")
        };
        ui.label(title(question, 22.0));
        ui.label(&self.title);
        ui.label(note(format!("Its link stops now, for everybody. {next}"), palette(ui)));
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        ui.add_space(12.0);
        if self.running.is_some() {
            ui.spinner();
            return Outcome::Open;
        }
        let mut outcome = Outcome::Open;
        ui.horizontal(|ui| {
            if button(ui, "", text, Look::Main).clicked() {
                let (board, id) = (board.clone(), self.id.clone());
                let act = if self.is_stop { Act::Stop { id } } else { Act::Remove { id } };
                self.error = None;
                let work = Task::start(ui.ctx(), move || board.change(act));
                self.running = Some(work.on_fault(CHANGE_FAULT));
            }
            if button(ui, "", "Cancel", Look::Ghost).clicked() {
                outcome = Outcome::Closed;
            }
        });
        outcome
    }
}
