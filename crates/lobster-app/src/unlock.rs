//! The question for the password or the key file of an encrypted database.

use std::path::PathBuf;

use eframe::egui::{Key, RichText, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::Secret;

use crate::theme::palette;
use crate::ui::{Look, button, card, heading, problem};

/// Asks for the secret of one file.
pub struct Unlock {
    pub path: PathBuf,
    /// A new database needs the password two times.
    pub is_new: bool,
    password: String,
    again: String,
    error: Option<String>,
    has_focus: bool,
}

pub enum Answer {
    Secret(Box<Secret>),
    Cancel,
}

impl Unlock {
    pub fn new(path: PathBuf, is_new: bool, error: Option<String>) -> Self {
        let (password, again) = Default::default();
        Self { path, is_new, password, again, error, has_focus: false }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Answer> {
        let p = palette(ui);
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(460.0);
            let name = self.path.file_name().unwrap_or_default().to_string_lossy();
            let title = if self.is_new { "Choose a password" } else { "Enter the password" };
            heading(ui, title);
            ui.label(RichText::new(name).color(p.muted));
            ui.add_space(10.0);
            let mut enter = false;
            let field = |text, hint: &str| {
                TextEdit::singleline(text).password(true).hint_text(hint).desired_width(420.0)
            };
            let first = ui.add(field(&mut self.password, "Password"));
            if !self.has_focus {
                first.request_focus();
                self.has_focus = true;
            }
            enter |= first.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if self.is_new {
                enter = false;
                let second = ui.add(field(&mut self.again, "The same password again"));
                enter |= second.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(6.0);
                let text = "Use 15 characters or more. Without the password, nobody can open the \
                            database again, and there is no way to get it back. The encryption is \
                            experimental: keep other backups.";
                ui.label(RichText::new(text).color(p.muted));
            }
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let main = if self.is_new { "Create" } else { "Unlock" };
                if button(ui, icon::LOCK_KEY_OPEN, main, Look::Main).clicked() || enter {
                    answer = self.password();
                }
                let key = if self.is_new { "Make a key file" } else { "Use a key file" };
                if button(ui, icon::KEY, key, Look::Quiet).clicked() {
                    answer = self.key_file();
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }

    fn password(&mut self) -> Option<Answer> {
        if !self.is_new {
            return Some(Answer::Secret(Box::new(Secret::password(&self.password))));
        }
        if self.password != self.again {
            self.error = Some("The two passwords are not the same.".into());
            return None;
        }
        self.keep(Secret::new_password(&self.password))
    }

    fn key_file(&mut self) -> Option<Answer> {
        let dialog = rfd::FileDialog::new();
        if !self.is_new {
            return self.keep(Secret::read_key(dialog.pick_file()?));
        }
        let path = dialog.set_file_name("lobster.key").save_file()?;
        self.keep(Secret::write_new_key(&path).and_then(|()| Secret::read_key(&path)))
    }

    fn keep(&mut self, secret: lobster_core::Result<Secret>) -> Option<Answer> {
        match secret {
            Ok(secret) => Some(Answer::Secret(Box::new(secret))),
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        }
    }
}
