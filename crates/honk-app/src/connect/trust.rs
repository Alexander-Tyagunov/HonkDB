//! The question about a computer or a server that this one does not know.

use eframe::egui::{RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use super::form::WIDTH;
use super::{Answer, Connect, Trying};
use crate::cloud::{Unknown, shown};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, problem};
use crate::web_view::Programs;

impl Connect {
    /// Asks one time about a computer or a server that this one does not know.
    pub(super) fn show_trust(
        &mut self,
        ui: &mut Ui,
        mut trying: Box<Trying>,
        unknown: &Unknown,
        programs: &Programs,
    ) -> Option<Answer> {
        let (title, text, print, is_changed) = match unknown {
            Unknown::Server { fingerprint, is_changed: false } => (
                "Trust this server?",
                "This is the first connection to this server, and no public authority proves its certificate. Compare \
                 the fingerprint with the one of your server. The app remembers it, and asks again only when it \
                 changes.",
                fingerprint,
                false,
            ),
            Unknown::Server { fingerprint, .. } => (
                "The server has another certificate",
                "It is not the one that this computer knows. This is normal after a new certificate on the server. \
                 If nobody changed it, somebody can be between you and the database, and would get your token.",
                fingerprint,
                true,
            ),
            Unknown::Computer { fingerprint, .. } => (
                "Trust this computer?",
                "This is the first SSH connection to this computer. Compare the fingerprint with the one of your \
                 server. SSH remembers it, and refuses another one later.",
                fingerprint,
                false,
            ),
            Unknown::Secret { .. } => return None,
        };
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            heading(ui, title);
            ui.label(RichText::new(shown(&trying.place.shown())).color(palette(ui).muted));
            ui.add_space(8.0);
            if is_changed {
                problem(ui, text);
            } else {
                ui.label(text);
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Fingerprint, SHA-256").color(palette(ui).muted));
            ui.monospace(shown(print));
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("error")
                    .max_height(100.0)
                    .show(ui, |ui| problem(ui, error));
            }
            self.show_help(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if self.opening.is_some() {
                    ui.spinner();
                    ui.label("Connecting");
                } else if button(ui, icon::PLUGS_CONNECTED, "Trust and connect", Look::Main)
                    .clicked()
                {
                    match unknown {
                        Unknown::Server { fingerprint, .. } => {
                            let place = trying.place.clone();
                            trying.place = place.with_proof(Some(fingerprint.clone()));
                        }
                        _ => trying.trust = Some(print.clone()),
                    }
                    self.connect(ui, programs, *trying);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    self.stop();
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }
}
