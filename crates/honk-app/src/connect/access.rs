//! A token for the owner of a server, who can sign in there with SSH: the app has the server add a user to its database,
//! see [`crate::connections::access`]. So nobody needs a terminal.

use eframe::egui::{Label, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use super::form::WIDTH;
use super::{Answer, Connect, Trying};
use crate::cloud::shown;
use crate::connections::access::{DAYS, GOOGLE_KEY};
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
            ui.set_width(WIDTH);
            heading(ui, "Get a new access");
            ui.label(RichText::new(shown(&trying.wanted.place.shown())).color(palette(ui).muted));
            ui.add_space(8.0);
            show_changes(ui, trying.machine.is_some(), trying.wanted.makes.as_deref());
            self.show_error(ui);
            self.show_help(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if button(ui, icon::PLUGS_CONNECTED, "Connect", Look::Main).clicked() {
                    self.connect(ui, programs, trying.clone());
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

/// What the next click changes outside of this computer. `user` is a new one of the database.
pub fn show_changes(ui: &mut Ui, has_machine: bool, user: Option<&str>) {
    let google = has_machine.then(|| GOOGLE_KEY.to_owned());
    let user = user.map(|user| {
        format!(
            "The database gets a new user, {user}. It can read and change the data, and ends after {DAYS} days."
        )
    });
    ui.label("Connect also does this, one time:");
    for text in google.into_iter().chain(user) {
        let text = RichText::new(format!("•  {text}")).color(palette(ui).muted);
        ui.add(Label::new(text).wrap());
    }
}
