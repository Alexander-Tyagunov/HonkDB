//! The page with the form: its title, its fields, what comes next, and the buttons.

use eframe::egui::{Label, OpenUrl, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use super::*;

/// How to get from nothing to a database in this window.
const GUIDE: &str = "https://honkdb.com/docs/server#in-the-desktop-app";
/// The least height of the fields. The rest of the window is for what is under them.
const LEAST: f32 = 120.0;

impl Connect {
    pub(super) fn show_form(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Answer> {
        if !self.is_known {
            self.list(ui, programs);
        }
        let mut answer = None;
        let shown = card(ui, |ui| {
            ui.set_width(WIDTH);
            self.show_title(ui);
            let way = self.form.way;
            if way.is_none()
                && let Some(place) = self.show_listed(ui)
            {
                self.page = Page::Joined(place);
                self.error = None;
            }
            // The buttons stay in the window, also in a small one.
            let top = ui.cursor().top().max(0.0);
            let height = (ui.ctx().content_rect().bottom() - top - self.below).max(LEAST);
            let fields = ScrollArea::vertical().id_salt("fields").max_height(height);
            let enter = fields.show(ui, |ui| {
                // The bar for the scrolling is at the right.
                ui.set_width(WIDTH - 8.0);
                if way.is_none() {
                    self.form.choose(ui);
                    return false;
                }
                let enter = self.form.show(ui, &programs.list);
                self.note.show(ui, &programs.vault);
                if self.form.is_open
                    && let Some(old) = &self.form.old
                {
                    progress::show_last(ui, old);
                }
                enter
            });
            let (enter, bottom) = (enter.inner, ui.cursor().top());
            if way != self.form.way {
                self.error = None;
            }
            if self.show_end(ui, programs, enter) {
                self.stop();
                answer = Some(Answer::Cancel);
            }
            bottom
        });
        let below = shown.response.rect.bottom() - shown.inner + 12.0;
        if (below - self.below).abs() > 0.5 {
            self.below = below;
            ui.ctx().request_repaint();
        }
        answer
    }

    fn show_title(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if self.form.way.is_some()
                && icon_button(ui, icon::ARROW_LEFT, "Another way to connect").clicked()
            {
                (self.form.way, self.error) = (None, None);
            }
            // The sign for the guide keeps its place.
            let title = match self.form.way {
                Some(_) if self.is_known => "Edit the connection",
                Some(way) => way.title(),
                None => "Connect to a cloud database",
            };
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - 40.0);
                heading(ui, title);
            });
            let help = "How to set this up. Opens the guide in your browser";
            if icon_button(ui, icon::QUESTION, help).clicked() {
                ui.ctx().open_url(OpenUrl::new_tab(GUIDE));
            }
        });
        ui.add_space(8.0);
    }

    /// What comes next, and the buttons. Returns `true` when the person selects Cancel.
    fn show_end(&mut self, ui: &mut Ui, programs: &Programs, enter: bool) -> bool {
        let p = palette(ui);
        let missing = self.form.missing();
        // An error about a field goes away with its reason.
        if self.missing != missing {
            (self.missing, self.error) = (missing, None);
        }
        ui.add_space(10.0);
        if let Some(error) = &self.error {
            // The text of ssh can be long, and the buttons stay in the window.
            ScrollArea::vertical()
                .id_salt("error")
                .max_height(150.0)
                .show(ui, |ui| problem(ui, error));
            self.show_help(ui);
        }
        let machine = self.form.new_machine();
        let is_ready = missing.is_none() && !self.needs_sign_in();
        let makes = if missing.is_none() { self.form.makes() } else { None };
        let changes = is_ready && (machine.is_some() || makes.is_some());
        if changes {
            access::show_changes(ui, machine.is_some(), makes.as_deref());
        }
        if self.form.way.is_some() && self.error.is_none() {
            let next = missing.or(self.form.is_unknown.then_some("Correct the host above."));
            let (shape, text, ink) = match next {
                Some(text) => (icon::ARROW_RIGHT, text, p.muted),
                None => (icon::CHECK_CIRCLE, "Ready to connect", p.live),
            };
            if changes {
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                sign(ui, shape, 20.0, ink);
                let text = RichText::new(text).size(15.0).strong().color(p.ink);
                ui.add(Label::new(text).wrap());
            });
        }
        ui.add_space(8.0);
        let mut is_over = false;
        ui.horizontal(|ui| {
            if self.form.way.is_some() {
                let look = if is_ready { Look::Main } else { Look::Quiet };
                let is_clicked = button(ui, icon::PLUGS_CONNECTED, "Connect", look).clicked();
                if (is_clicked || enter) && !self.needs_sign_in() {
                    self.start(ui, programs, true);
                }
                // Without a token there is nothing to save yet.
                if is_ready && !changes && button(ui, icon::CHECK, "Save", Look::Quiet).clicked() {
                    self.start(ui, programs, false);
                }
            }
            is_over = button(ui, "", "Cancel", Look::Ghost).clicked();
        });
        is_over
    }

    /// Connects, or only saves what is in the form.
    fn start(&mut self, ui: &Ui, programs: &Programs, connects: bool) {
        self.form.complete();
        let (place, secrets) = match self.form.place() {
            Ok(parts) => parts,
            Err(error) => {
                // The wrong field can be there.
                self.form.is_open |= self.form.missing().is_none();
                self.error = Some(error.into());
                return;
            }
        };
        if self.stored.as_ref().is_some_and(|stored| stored.is_for_another(&place, &secrets)) {
            self.stored = None;
            self.form.forget_secrets();
            self.missing = self.form.missing();
            self.error = Some(MOVED.into());
            return;
        }
        let keeps = self.form.keeps;
        let machine = self.form.new_machine();
        if connects {
            let mut trying = Trying::new(place, secrets);
            (trying.keeps, trying.machine) = (keeps, machine);
            if trying.wanted.secrets.token.is_empty() {
                trying.wanted.makes = self.form.makes();
            }
            return self.connect(ui, programs, trying);
        }
        if machine.is_some() {
            self.error = Some("Press Connect the first time, so that Google accepts a key.".into());
            return;
        }
        if secrets.token.is_empty() && keeps {
            self.error = Some("Paste a token, or press Connect and HonkDB makes one.".into());
            return;
        }
        self.error = None;
        let (vault, list) = (programs.vault.clone(), programs.list.clone());
        self.opening = Some(Task::start(ui.ctx(), move || {
            if keeps {
                vault.save(&place, &secrets)?;
            } else {
                vault.remove(&place, &list)?;
            }
            Ok(Step::Saved(place))
        }));
    }
}
