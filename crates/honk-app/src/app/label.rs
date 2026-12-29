//! The names and colors of the databases in the window, and the dialog that changes them.

use eframe::egui::{Key, RichText, Ui};
use egui_phosphor::regular as icon;

use super::{App, WARNING_TIME};
use crate::label::{Edited, Label};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, problem};

/// The dialog for one database.
pub(super) struct Labelling {
    key: u64,
    label: Label,
    has_focus: bool,
    error: Option<&'static str>,
}

impl App {
    pub(super) fn ask_label(&mut self, at: usize) {
        let entry = &self.databases[at];
        let label = entry.label.clone();
        self.labelling = Some(Labelling { key: entry.key, label, has_focus: false, error: None });
    }

    pub(super) fn show_labelling(&mut self, ui: &Ui) {
        let Some(labelling) = &mut self.labelling else { return };
        // An earlier action of this frame can have removed it.
        let Some(at) = self.databases.iter().position(|one| one.key == labelling.key) else {
            self.labelling = None;
            return;
        };
        let place = self.databases[at].place();
        let (mut save, mut cancel) = (false, false);
        dialog(ui.ctx(), "label").show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(title("Name and color", 20.0));
            // The real place, so that a wrong label can be found and corrected here.
            ui.label(RichText::new(place).color(palette(ui).muted));
            ui.add_space(8.0);
            let has_focus = std::mem::replace(&mut labelling.has_focus, true);
            save = labelling.label.edit(ui, 400.0, !has_focus, false);
            ui.add_space(6.0);
            let text = "They stay on this computer. The database does not change.";
            ui.label(note(text, palette(ui)));
            if let Some(error) = labelling.error {
                ui.add_space(8.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                save |= button(ui, icon::CHECK, "Save", Look::Main).clicked();
                cancel = button(ui, "", "Cancel", Look::Ghost).clicked();
            });
        });
        cancel |= ui.input(|i| i.key_pressed(Key::Escape));
        if save && !cancel {
            labelling.error = labelling.label.check().err();
            save = labelling.error.is_none();
        }
        if save {
            let label = labelling.label.clone();
            self.set_label(ui, at, &label);
        }
        if save || cancel {
            self.labelling = None;
        }
    }

    /// Shows and saves the label of a database. When the file cannot be written, the window still shows the label.
    pub(super) fn set_label(&mut self, ui: &Ui, at: usize, label: &Label) {
        let label = label.cleaned();
        let known = self.databases[at].known.clone();
        let key = known.key();
        for entry in &mut self.databases {
            if entry.known.key() == key {
                entry.label = label.clone();
            }
        }
        let saved = self.list.labels().save(&known, &label, || self.list.read());
        self.labels.insert(key, label);
        if let Err(error) = saved {
            self.tell(ui, error, WARNING_TIME);
        }
    }
}
