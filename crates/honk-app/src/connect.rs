//! The question for a database on a server: one of the key ring, or an address and a token.
//!
//! With the key ring, the person types its password one time for all databases, see [`crate::ring`].
//!
//! The app keeps only the place after its end, and never the token or the path of its file. `ssh` of the system has the keys of the person, and
//! `honk app-link` next to the app makes the connection.

use std::path::PathBuf;

use eframe::egui::{
    Key, OpenUrl, Response, RichText, ScrollArea, TextEdit, Ui, text_edit::TextEditState,
};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{Cloud, Connecting, Place, Token, shown};
use crate::label::Label;
use crate::ring::{LONGEST_PASSWORD, Opened, empty_password};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, icon_button, problem};
use crate::web_view::Programs;

/// How to get from nothing to a database in this window.
const GUIDE: &str = "https://honkdb.com/docs/server#in-the-desktop-app";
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
    /// The name and the color in the form, and the ones from before.
    label: Label,
    old_label: Label,
    error: Option<String>,
    has_focus: bool,
    opening: Option<Task<Result<Step, String>>>,
    connecting: Connecting,
    /// The databases of the key ring.
    listing: Option<Task<Result<Vec<Place>, String>>>,
    listed: Option<Result<Vec<Place>, String>>,
    /// The person selected this database of the key ring.
    joined: Option<Place>,
    /// The key ring needs its password.
    is_locked: bool,
    password: Zeroizing<String>,
}

enum Step {
    Open(Cloud),
    /// The key ring needs its password first.
    Locked,
}

pub enum Answer {
    /// The label is there when the person changed it.
    Open(Cloud, Option<Label>),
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
            label: Label::default(),
            old_label: Label::default(),
            error: None,
            has_focus: false,
            opening: None,
            connecting: Connecting::default(),
            listing: None,
            listed: None,
            joined: None,
            is_locked: false,
            password: empty_password(),
        }
    }
}

fn empty_token() -> Zeroizing<String> {
    Zeroizing::new(String::with_capacity(LONGEST_TOKEN))
}

impl Connect {
    /// The same place again, after its connection ended. Without the key ring, the person gives the token
    /// again.
    pub fn again(place: Place, label: Label) -> Self {
        let new = Self { old_label: label.clone(), label, ..Self::default() };
        if place.login.is_some() {
            return Self { joined: Some(place), ..new };
        }
        let Place { host, port, cert, .. } = place;
        Self { host, port: port.to_string(), cert, ..new }
    }

    pub fn show(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Answer> {
        match finished(&mut self.opening) {
            Some(Ok(Step::Open(cloud))) => {
                // An empty form must not take the label of a database that is in the list already.
                let label = (self.label != self.old_label).then(|| self.label.clone());
                return Some(Answer::Open(cloud, label));
            }
            Some(Ok(Step::Locked)) => (self.is_locked, self.has_focus) = (true, false),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if let Some(place) = self.joined.clone() {
            return self.show_joined(ui, &place, programs);
        }
        self.list(ui, programs);
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            ui.horizontal(|ui| {
                heading(ui, "Connect to a cloud database");
                let help = "How to set this up. Opens the guide in your browser";
                if icon_button(ui, icon::QUESTION, help).clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(GUIDE));
                }
            });
            ui.add_space(8.0);
            let is_connecting = self.opening.is_some();
            if !is_connecting && let Some(place) = self.show_listed(ui) {
                self.joined = Some(place);
                self.error = None;
            }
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
                    self.start(ui, programs);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    self.connecting.stop();
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }

    /// Asks for the databases of the key ring, one time.
    fn list(&mut self, ui: &Ui, programs: &Programs) {
        if self.listed.is_none() && self.listing.is_none() {
            let programs = programs.clone();
            self.listing = Some(Task::start(ui.ctx(), move || programs.ring.list(&programs.honk)));
        }
        if let Some(listed) = finished(&mut self.listing) {
            self.listed = Some(listed);
        }
    }

    /// The databases of the key ring. Returns the one that the person selects.
    fn show_listed(&self, ui: &mut Ui) -> Option<Place> {
        let muted = palette(ui).muted;
        let mut selected = None;
        match self.listed.as_ref()? {
            Ok(places) if places.is_empty() => return None,
            Ok(places) => {
                ui.label(RichText::new("Your key ring").color(muted));
                ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                    for place in places {
                        let name = shown(&place.shown());
                        if button(ui, icon::KEY, &name, Look::Quiet).clicked() {
                            selected = Some(place.clone());
                        }
                    }
                });
                ui.add_space(10.0);
                ui.label(RichText::new("Or another one, with a token").color(muted));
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
    fn show_joined(&mut self, ui: &mut Ui, place: &Place, programs: &Programs) -> Option<Answer> {
        // One that is not locked needs no more click.
        if self.opening.is_none() && !self.is_locked && self.error.is_none() {
            self.start_joined(ui, place, programs, None);
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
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
                ScrollArea::vertical().max_height(100.0).show(ui, |ui| problem(ui, error));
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
                    let password = std::mem::replace(&mut self.password, empty_password());
                    if !self.is_locked {
                        self.start_joined(ui, place, programs, None);
                    } else if !password.is_empty() {
                        self.start_joined(ui, place, programs, Some(password));
                    }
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
    fn show_password(&mut self, ui: &mut Ui) -> bool {
        let muted = palette(ui).muted;
        let label = ui.label(RichText::new("Password of your key ring").color(muted));
        let input = TextEdit::singleline(&mut *self.password)
            .password(true)
            .char_limit(LONGEST_PASSWORD)
            .desired_width(WIDTH);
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

    fn start_joined(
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
            let token = match programs.ring.open(&programs.honk, &place, password.as_ref())? {
                Opened::Token(token) => Token::Text(token),
                Opened::Locked => return Ok(Step::Locked),
            };
            Cloud::open(&ctx, &programs.honk, place, &token, &connecting).map(Step::Open)
        }));
    }

    /// Returns `true` when the person pressed Enter.
    fn show_fields(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui);
        let muted = |text: &str| RichText::new(text).color(p.muted);
        let mut enter = false;
        let mut field = |ui: &mut Ui, name: &str, input: TextEdit<'_>, width: f32| {
            let label = ui.label(muted(name));
            // The list of the key ring comes later, above the fields. Without a name, the field loses the focus then.
            let input = input.id_salt(name).desired_width(width);
            let response = ui.add(input).labelled_by(label.id);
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
            "Port of honk serve on that computer",
            TextEdit::singleline(&mut self.port),
            90.0,
        );
        ui.add_space(4.0);
        if self.token_file.is_none() {
            let input = TextEdit::singleline(&mut *self.token)
                .password(true)
                .char_limit(LONGEST_TOKEN)
                .hint_text("hnk_…");
            let token = field(ui, "Token, with the role read or write", input, WIDTH);
            forget(ui, &token);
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
        ui.add_space(6.0);
        enter | self.label.edit(ui, WIDTH, false)
    }

    fn start(&mut self, ui: &Ui, programs: &Programs) {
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
        let (ctx, honk) = (ui.ctx().clone(), programs.honk.clone());
        let connecting = self.connecting.clone();
        self.opening = Some(Task::start(ui.ctx(), move || {
            Cloud::open(&ctx, &honk, place, &token, &connecting).map(Step::Open)
        }));
    }

    /// The program checks the address again, before `ssh` gets it.
    fn place(&mut self) -> Result<(Place, Token), &'static str> {
        self.label.check()?;
        // `ssh` would ask the network for a computer with this name.
        if is_token(&self.host) {
            return Err(
                "The text under Computer is a token. Paste it under Token, and write the address of the computer, \
                        for example anna@db.example.com.",
            );
        }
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
        Ok((Place { host, port, cert: self.cert.clone(), login: None }, token))
    }
}

/// Undo would keep a copy of the secret.
fn forget(ui: &Ui, field: &Response) {
    if let Some(mut state) = TextEditState::load(ui.ctx(), field.id) {
        state.clear_undoer();
        state.store(ui.ctx(), field.id);
    }
}

/// Whether a text has a token of `honk serve` in it, also only the start of one.
pub fn is_token(text: &str) -> bool {
    text.contains("hnk_")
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
