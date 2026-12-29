//! A token for the owner of a server, who can sign in there with SSH: the app has the server add a user to its database,
//! see [`crate::connections::access`]. So nobody needs a terminal.

use eframe::egui::{RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use super::form::WIDTH;
use super::{Answer, Connect, Page, Trying};
use crate::cloud::shown;
use crate::connections::access::DAYS;
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, problem};
use crate::web_view::Programs;

impl Connect {
    /// Says what the next click changes, and does it.
    pub(super) fn show_access(
        &mut self,
        ui: &mut Ui,
        trying: &Trying,
        programs: &Programs,
    ) -> Option<Answer> {
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            heading(ui, "Connect to your server");
            ui.label(RichText::new(shown(&trying.place.shown())).color(palette(ui).muted));
            ui.add_space(8.0);
            show_changes(ui, trying);
            self.show_error(ui);
            self.show_help(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if self.opening.is_some() {
                    ui.spinner();
                    ui.label("Connecting. The first time can take a minute");
                } else {
                    if button(ui, icon::PLUGS_CONNECTED, "Connect", Look::Main).clicked() {
                        self.connect(ui, programs, trying.clone());
                    }
                    if button(ui, icon::PENCIL_SIMPLE, "Back to the form", Look::Quiet).clicked() {
                        self.form = trying.form(self.form.label.clone());
                        self.page = Page::Form;
                    }
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    self.stop();
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }

    fn show_error(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.add_space(8.0);
            ScrollArea::vertical()
                .id_salt("error")
                .max_height(160.0)
                .show(ui, |ui| problem(ui, error));
        }
    }
}

/// What the next click changes outside of this computer.
fn show_changes(ui: &mut Ui, trying: &Trying) {
    let mut all = Vec::new();
    if trying.machine.is_some() {
        all.push(
            "Google accepts an SSH key of this computer for your account or project. When this computer has none, \
             Google's program makes one."
                .to_owned(),
        );
    }
    if let Some(user) = &trying.makes {
        all.push(format!(
            "The database gets a new user, {user}. It can read and change the data, and ends after {DAYS} days."
        ));
    }
    if !all.is_empty() {
        ui.label("With Connect, HonkDB does this:");
        all.push(
            "This computer saves the access, so you do not have to look for a key or a token."
                .into(),
        );
    }
    for text in all {
        ui.horizontal_wrapped(|ui| ui.label(format!("•  {text}")));
    }
}
