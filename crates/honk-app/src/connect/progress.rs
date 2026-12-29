//! What a person sees while the app connects: each part with its time, and nothing to fill in.

use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::{Id, Label, RichText, Ui};
use egui_phosphor::regular as icon;

use super::form::WIDTH;
use super::{Answer, Connect, Page};
use crate::cloud::{Place, shown};
use crate::connections::steps::{Part, Step};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, sign};

/// The times of the last connections, by the text of their places.
type Times = HashMap<String, Vec<Part>>;

fn times() -> Id {
    Id::unique("the times of the last connections")
}

/// Keeps the times of a good connection until the end of the app.
pub fn keep(ui: &Ui, place: &Place, parts: Vec<Part>) {
    ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Times>(times()).insert(place.shown(), parts);
    });
}

/// Says what the last connection to this place took.
pub fn show_last(ui: &mut Ui, place: &Place) {
    let parts = ui.data(|data| {
        data.get_temp::<Times>(times()).and_then(|mut all| all.remove(&place.shown()))
    });
    let Some(parts) = parts else { return };
    let part = |part: &Part| {
        part.seconds().map(|seconds| format!("{} {seconds:.1} s", part.step.text(place)))
    };
    let text: Vec<_> = parts.iter().filter_map(part).collect();
    let text = format!("The last connection: {}.", text.join(", "));
    ui.label(RichText::new(text).color(palette(ui).muted));
}

impl Connect {
    /// Shows the parts of the connection in the place of the form.
    pub(super) fn show_progress(&mut self, ui: &mut Ui, place: &Place) -> Option<Answer> {
        let p = palette(ui);
        let mut answer = None;
        let parts = self.connecting.steps.all();
        card(ui, |ui| {
            ui.set_width(WIDTH);
            heading(ui, "Connecting");
            let place_text = RichText::new(shown(&place.shown())).color(p.muted);
            ui.add(Label::new(place_text).wrap());
            ui.add_space(10.0);
            for part in &parts {
                let (is_running, seconds) = (part.is_running(), part.seconds());
                ui.horizontal_top(|ui| {
                    if is_running {
                        ui.add(eframe::egui::Spinner::new().size(18.0));
                    } else {
                        let (shape, ink) = match seconds {
                            Some(_) => (icon::CHECK_CIRCLE, p.live),
                            None => (icon::CIRCLE, p.muted),
                        };
                        sign(ui, shape, 18.0, ink);
                    }
                    let ink = if is_running { p.ink } else { p.muted };
                    let time = seconds.map(|seconds| format!("   {seconds:.1} s"));
                    let text = part.step.text(place).to_owned() + &time.unwrap_or_default();
                    ui.add(Label::new(RichText::new(text).color(ink)).wrap());
                });
                ui.add_space(4.0);
            }
            if parts.iter().any(|part| part.step == Step::Key) {
                let text =
                    "The first time can take a minute, because Google sends the key to the server.";
                ui.add(Label::new(RichText::new(text).color(p.muted)).wrap());
            }
            ui.add_space(10.0);
            if button(ui, "", "Cancel", Look::Quiet).clicked() {
                self.stop();
                (self.opening, self.going) = (None, None);
                // What the person wrote is still there.
                if !matches!(self.page, Page::Form) {
                    answer = Some(Answer::Cancel);
                }
            }
        });
        // The spinner moves, and a part can be over.
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        answer
    }
}
