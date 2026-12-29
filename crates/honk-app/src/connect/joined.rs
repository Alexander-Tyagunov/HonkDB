//! The databases of the key ring, which the person joined with `honk login add`, see [`crate::ring`].

use eframe::egui::{Key, RichText, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use super::fields::forget;
use super::form::WIDTH;
use super::{Answer, Connect, Step};
use crate::cloud::{Cloud, Connecting, Place, Secrets, Wanted, shown};
use crate::ring::{LONGEST_PASSWORD, Opened, empty_password};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, problem};
use crate::web_view::Programs;

impl Connect {
    /// Asks for the databases of the key ring, one time.
    pub(super) fn list(&mut self, ui: &Ui, programs: &Programs) {
        if self.listed.is_none() && self.listing.is_none() {
            let programs = programs.clone();
            self.listing = Some(Task::start(ui.ctx(), move || programs.ring.list(&programs.honk)));
        }
        if let Some(listed) = finished(&mut self.listing) {
            self.listed = Some(listed);
        }
    }

    /// The databases of the key ring. Returns the one that the person selects.
    pub(super) fn show_listed(&self, ui: &mut Ui) -> Option<Place> {
        let muted = palette(ui).muted;
        let mut selected = None;
        match self.listed.as_ref()? {
            Ok(places) if places.is_empty() => return None,
            Ok(places) => {
                ui.label(RichText::new("Your key ring").color(muted));
                ScrollArea::vertical().id_salt("ring").max_height(150.0).show(ui, |ui| {
                    for place in places {
                        let name = shown(&place.shown());
                        if button(ui, icon::KEY, &name, Look::Quiet).clicked() {
                            selected = Some(place.clone());
                        }
                    }
                });
                ui.add_space(10.0);
                ui.label(RichText::new("Or another one").color(muted));
                ui.add_space(4.0);
            }
            Err(error) => {
                problem(ui, error);
                ui.add_space(8.0);
            }
        }
        selected
    }

    /// Connects to a database of the key ring, and asks for its password when it is locked.
    pub(super) fn show_joined(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        programs: &Programs,
    ) -> Option<Answer> {
        // One that is not locked needs no more click.
        if self.opening.is_none() && !self.is_locked && self.error.is_none() {
            self.start_joined(ui, place, programs, None);
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_width(WIDTH);
            let is_connecting = self.opening.is_some();
            heading(ui, if self.is_locked { "Open your key ring" } else { "Connect" });
            ui.label(RichText::new(shown(&place.shown())).color(palette(ui).muted));
            ui.add_space(8.0);
            let mut enter = false;
            if self.is_locked && !is_connecting {
                enter = self.show_password(ui);
            }
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("error")
                    .max_height(100.0)
                    .show(ui, |ui| problem(ui, error));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let (icon, name) = match self.is_locked {
                    true => (icon::LOCK_KEY_OPEN, "Unlock"),
                    false => (icon::ARROW_CLOCKWISE, "Try again"),
                };
                if is_connecting {
                    ui.spinner();
                    ui.label("Connecting");
                } else if button(ui, icon, name, Look::Main).clicked() || enter {
                    let password = self.password.take().unwrap_or_else(empty_password);
                    if !self.is_locked {
                        self.start_joined(ui, place, programs, None);
                    } else if !password.is_empty() {
                        self.start_joined(ui, place, programs, Some(password));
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

    /// Returns `true` when the person pressed Enter.
    fn show_password(&mut self, ui: &mut Ui) -> bool {
        let muted = palette(ui).muted;
        let label = ui.label(RichText::new("Password of your key ring").color(muted));
        let input = TextEdit::singleline(&mut **self.password.get_or_insert_with(empty_password))
            .password(true)
            .char_limit(LONGEST_PASSWORD)
            .desired_width(WIDTH - 16.0);
        let field = ui.add(input).labelled_by(label.id);
        forget(ui, &field);
        if !self.has_focus {
            field.request_focus();
            self.has_focus = true;
        }
        ui.add_space(6.0);
        let text = "It opens all databases that you joined with honk login add. The key ring closes with the app, \
                    and after 30 minutes in which you open no database with it.";
        ui.label(RichText::new(text).color(muted));
        field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    pub(super) fn start_joined(
        &mut self,
        ui: &Ui,
        place: &Place,
        programs: &Programs,
        password: Option<Zeroizing<String>>,
    ) {
        self.error = None;
        self.connecting = Connecting::default();
        let (ctx, programs, place) = (ui.ctx().clone(), programs.clone(), place.clone());
        let connecting = self.connecting.clone();
        self.opening = Some(Task::start(ui.ctx(), move || {
            let secrets = match programs.ring.open(&programs.honk, &place, password.as_ref())? {
                Opened::Token(token) => Secrets { token, ssh: Zeroizing::default() },
                Opened::Locked => return Ok(Step::Locked),
            };
            let mut wanted = Wanted { place, secrets, trust: None, makes: None };
            let cloud = Cloud::open(&ctx, &programs.honk, &mut wanted, &connecting)?;
            Ok(Step::Open(Box::new(cloud), None))
        }));
    }
}
