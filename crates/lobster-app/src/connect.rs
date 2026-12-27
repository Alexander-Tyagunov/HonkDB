//! The question for a database on another computer: its address and a token.
//!
//! The app keeps only the place after its end, and never the token or the path of its file. `ssh` of the system has the keys of the person, and
//! `lobster app-link` next to the app makes the connection.

use std::path::{Path, PathBuf};

use eframe::egui::{Key, RichText, ScrollArea, TextEdit, Ui, text_edit::TextEditState};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{Cloud, Connecting, Place, Token};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, icon_button, problem};

const PORT: u16 = 7600;
const WIDTH: f32 = 420.0;
/// A token never needs more. A text that grows would leave copies of its parts in the memory.
const LONGEST_TOKEN: usize = 256;

pub struct Connect {
    host: String,
    port: String,
    token: Zeroizing<String>,
    token_file: Option<PathBuf>,
    cert: Option<PathBuf>,
    error: Option<String>,
    has_focus: bool,
    opening: Option<Task<Result<Cloud, String>>>,
    connecting: Connecting,
}

pub enum Answer {
    Open(Cloud),
    Cancel,
}

impl Default for Connect {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: PORT.to_string(),
            token: empty_token(),
            token_file: None,
            cert: None,
            error: None,
            has_focus: false,
            opening: None,
            connecting: Connecting::default(),
        }
    }
}

fn empty_token() -> Zeroizing<String> {
    Zeroizing::new(String::with_capacity(LONGEST_TOKEN))
}

impl Connect {
    /// The same place again, after its connection ended. The person gives the token again.
    pub fn again(Place { host, port, cert }: Place) -> Self {
        Self { host, port: port.to_string(), cert, ..Self::default() }
    }

    pub fn show(&mut self, ui: &mut Ui, lobster: &Path) -> Option<Answer> {
        match finished(&mut self.opening) {
            Some(Ok(cloud)) => return Some(Answer::Open(cloud)),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            heading(ui, "Connect to a cloud database");
            ui.add_space(8.0);
            let is_connecting = self.opening.is_some();
            let enter = ui.add_enabled_ui(!is_connecting, |ui| self.show_fields(ui)).inner;
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                // The text of ssh can be long, and the buttons stay in the window.
                ScrollArea::vertical().max_height(100.0).show(ui, |ui| problem(ui, error));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if is_connecting {
                    ui.spinner();
                    ui.label(format!("Connecting to {}", self.host));
                } else if button(ui, icon::PLUGS_CONNECTED, "Connect", Look::Main).clicked()
                    || enter
                {
                    self.start(ui, lobster);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    self.connecting.stop();
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }

    /// Returns `true` when the person pressed Enter.
    fn show_fields(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui);
        let muted = |text: &str| RichText::new(text).color(p.muted);
        let mut enter = false;
        let mut field = |ui: &mut Ui, name: &str, input: TextEdit<'_>, width: f32| {
            let label = ui.label(muted(name));
            let response = ui.add(input.desired_width(width)).labelled_by(label.id);
            enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            response
        };
        let input = TextEdit::singleline(&mut self.host).hint_text("anna@db.example.com");
        let host = field(ui, "Computer, as for ssh", input, WIDTH);
        if !self.has_focus {
            host.request_focus();
            self.has_focus = true;
        }
        ui.add_space(4.0);
        field(
            ui,
            "Port of lobster serve on that computer",
            TextEdit::singleline(&mut self.port),
            90.0,
        );
        ui.add_space(4.0);
        if self.token_file.is_none() {
            let input = TextEdit::singleline(&mut *self.token)
                .password(true)
                .char_limit(LONGEST_TOKEN)
                .hint_text("lob_…");
            let token = field(ui, "Token, with the role read or write", input, WIDTH);
            // Undo would keep a copy of the token.
            if let Some(mut state) = TextEditState::load(ui.ctx(), token.id) {
                state.clear_undoer();
                state.store(ui.ctx(), token.id);
            }
        }
        ui.horizontal_wrapped(|ui| {
            file(ui, "Use a token file", "Token file", &mut self.token_file);
            file(ui, "Choose a certificate", "Certificate", &mut self.cert);
        });
        ui.add_space(6.0);
        ui.label(muted(if self.cert.is_some() {
            "Only the server with this certificate gets the token."
        } else {
            "The token goes to the program at this port. SSH proves the computer, and not the program. \
             The app does not keep the token."
        }));
        enter
    }

    fn start(&mut self, ui: &Ui, lobster: &Path) {
        self.error = None;
        let (place, token) = match self.place() {
            Ok(parts) => parts,
            Err(error) => {
                self.error = Some(error.into());
                return;
            }
        };
        self.host.clone_from(&place.host);
        self.connecting = Connecting::default();
        let (ctx, lobster) = (ui.ctx().clone(), lobster.to_owned());
        let connecting = self.connecting.clone();
        self.opening = Some(Task::start(ui.ctx(), move || {
            Cloud::open(&ctx, &lobster, place, &token, &connecting)
        }));
    }

    /// The program checks the address again, before `ssh` gets it.
    fn place(&mut self) -> Result<(Place, Token), &'static str> {
        let host = self.host.trim();
        let host = host.strip_prefix("ssh://").unwrap_or(host).trim_end_matches('/').to_owned();
        if !is_address(&host) {
            return Err("Write the address as for ssh, for example anna@db.example.com.");
        }
        let port = self.port.trim().parse().ok().filter(|port| *port > 0);
        let port = port.ok_or("The port is a number from 1 to 65535.")?;
        let token = match &self.token_file {
            Some(file) => Token::File(file.clone()),
            None if self.token.trim().is_empty() => {
                return Err("Paste a token, or use a token file.");
            }
            None => {
                // The memory of the field gets empty when this value goes away.
                let text = std::mem::replace(&mut self.token, empty_token());
                Token::Text(Zeroizing::new(text.trim().to_owned()))
            }
        };
        Ok((Place { host, port, cert: self.cert.clone() }, token))
    }
}

/// Whether `ssh` can get this text as an address and not as an option.
pub fn is_address(host: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "@.-_:[]".contains(c);
    !host.is_empty() && !host.starts_with('-') && host.chars().all(is_plain)
}

/// Selects a file, or shows the one that is there.
fn file(ui: &mut Ui, choose: &str, name: &str, path: &mut Option<PathBuf>) {
    match path {
        None => {
            if button(ui, icon::FILE, choose, Look::Quiet).clicked() {
                *path = rfd::FileDialog::new().pick_file();
            }
        }
        Some(file) => {
            let short = file.file_name().unwrap_or_default().to_string_lossy();
            ui.label(format!("{name}: {short}")).on_hover_text(file.display().to_string());
            if icon_button(ui, icon::X, &format!("Without {}", name.to_lowercase())).clicked() {
                *path = None;
            }
        }
    }
}
