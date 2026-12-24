//! The list of clean-up steps that an import and an export share. A step is one line of text.

use eframe::egui::{Key, TextEdit, TextStyle, Ui};
use egui_phosphor::regular as icon;
use lobster_import::{STEPS, Step};

use crate::theme::{note, palette};
use crate::ui::{caption, icon_button, problem};

/// What each step does, in the order of [`STEPS`].
const NAMES: [&str; STEPS.len()] = [
    "Remove spaces around texts",
    "Rename a column",
    "Leave columns out",
    "Keep only some columns",
    "Split a column",
    "Join columns",
    "Read dates",
    "Read money and numbers",
    "Set a type",
    "Replace a value",
    "Calculate a column",
    "Keep only some rows",
    "Remove duplicates",
];

/// The editor. The text of a step can be wrong while the user writes it.
#[derive(Default)]
pub struct StepList {
    lines: Vec<String>,
    /// The new step.
    draft: String,
    error: Option<String>,
}

impl StepList {
    pub fn new(steps: &[Step]) -> Self {
        let lines = steps.iter().map(Step::to_string).collect();
        Self { lines, ..Self::default() }
    }

    /// Shows the steps, and returns the new ones after a change.
    pub fn show(&mut self, ui: &mut Ui) -> Option<Vec<Step>> {
        let p = palette(ui);
        let mut is_changed = false;
        caption(ui, "Steps");
        if self.lines.is_empty() {
            ui.label(note("No steps: the data stays as it is.", p));
        }
        let mut removed = None;
        for (i, line) in self.lines.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                is_changed |= input(ui, ("step", i), line, "", 36.0);
                if icon_button(ui, icon::X, &format!("Remove step {}", i + 1)).clicked() {
                    removed = Some(i);
                }
            });
        }
        if let Some(i) = removed {
            self.lines.remove(i);
            is_changed = true;
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let is_done = input(ui, "new step", &mut self.draft, "where total > 0", 36.0);
            let is_clicked = icon_button(ui, icon::PLUS, "Add this step").clicked();
            if (is_done || is_clicked) && !self.draft.trim().is_empty() {
                match Step::read(self.draft.trim()) {
                    Ok(step) => {
                        self.lines.push(step.to_string());
                        self.draft.clear();
                        is_changed = true;
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        });
        ui.menu_button("Examples of steps", |ui| {
            for (name, (_, example)) in NAMES.iter().zip(STEPS) {
                if ui.button(*name).on_hover_text(example).clicked() {
                    self.draft = example.to_owned();
                    self.error = None;
                }
            }
        });
        let mut changed = None;
        if is_changed {
            let steps = self.lines.iter().map(|line| Step::read(line.trim()));
            match steps.collect::<Result<Vec<_>, _>>() {
                Ok(steps) => (self.error, changed) = (None, Some(steps)),
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        changed
    }
}

/// One line of text. Returns `true` when the user finishes a change.
fn input(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    text: &mut String,
    hint: &str,
    right: f32,
) -> bool {
    let response = ui.add(
        TextEdit::singleline(text)
            .id_salt(salt)
            .font(TextStyle::Monospace)
            .hint_text(hint)
            .desired_width((ui.available_width() - right - 12.0).max(80.0)),
    );
    // Without a change, a click in the line and out of it must not read the file again.
    let old = response.id.with("before");
    if response.gained_focus() {
        ui.data_mut(|data| data.insert_temp(old, text.clone()));
    }
    let is_enter = ui.input(|input| input.key_pressed(Key::Enter));
    let before: Option<String> = ui.data(|data| data.get_temp(old));
    response.lost_focus() && (is_enter || before.is_some_and(|before| before != *text))
}
