//! The question for a database on a server: its host, its port and a token, with `ssh` when it is necessary.
//!
//! The person gives this one time. The place goes to the list of the databases, and the token and the password go to
//! [`crate::vault`]. After that, a click opens the database, also after the next start of the app. With the key ring,
//! the person types its password one time for all databases, see [`crate::ring`].
//!
//! `honk app-link` next to the app makes the connection.

use eframe::egui::{Key, OpenUrl, RichText, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{Cloud, Connecting, Place, Refused, Secrets, Unknown, shown};
use crate::google::{self, Help, Signing};
use crate::label::Label;
use crate::ring::{LONGEST_PASSWORD, Opened, empty_password};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, icon_button, problem};
use crate::web_view::Programs;

mod form;

use form::{Form, WIDTH, forget};
pub use form::{is_address, is_proxy, is_token};

/// How to get from nothing to a database in this window.
const GUIDE: &str = "https://honkdb.com/docs/server#in-the-desktop-app";
/// The height of the title, the buttons and the space around them.
const ROOM: f32 = 200.0;
/// The most height of an error, with its space.
const ERROR: f32 = 116.0;

#[derive(Default)]
pub struct Connect {
    page: Page,
    form: Form,
    old_label: Label,
    /// The app knows this place already. The one from before stays until the new one is good.
    is_known: bool,
    error: Option<String>,
    has_focus: bool,
    opening: Option<Task<Result<Step, Failed>>>,
    connecting: Connecting,
    /// The sign-in to Google in the browser.
    signing_in: Option<Task<Result<(), String>>>,
    signing: Signing,
    /// The databases of the key ring.
    listing: Option<Task<Result<Vec<Place>, String>>>,
    listed: Option<Result<Vec<Place>, String>>,
    /// The key ring needs its password.
    is_locked: bool,
    password: Option<Zeroizing<String>>,
}

#[derive(Default)]
enum Page {
    #[default]
    Form,
    /// A saved connection, which opens without a question.
    Saved(Place),
    /// The app reads the secrets for the form.
    Editing(Place),
    /// The person decides about another computer.
    Trust(Box<Trying>, Unknown),
    /// A database of the key ring.
    Joined(Place),
}

/// What the app connects to.
#[derive(Clone)]
struct Trying {
    place: Place,
    secrets: Secrets,
    keeps: bool,
    /// The key of a new computer that the person accepted.
    trust: Option<String>,
}

enum Step {
    /// The text says why the token is not saved.
    Open(Box<Cloud>, Option<String>),
    /// The person wanted only to save it.
    Saved(Place),
    /// The secrets for the form, or for a connection.
    Read(Option<Secrets>),
    /// The key ring needs its password first.
    Locked,
}

struct Failed {
    refused: Refused,
    /// The person can decide, and then the app tries this again.
    trying: Option<Box<Trying>>,
}

impl<T: Into<Refused>> From<T> for Failed {
    fn from(refused: T) -> Self {
        Self { refused: refused.into(), trying: None }
    }
}

pub enum Answer {
    /// The label is there when the person changed it. The text is a problem that does not stop the work.
    Open(Box<Cloud>, Option<Label>, Option<String>),
    /// It is saved, and not open.
    Save(Place, Label),
    Cancel,
}

impl Connect {
    /// A place that the app knows. It opens at once when its secrets are saved.
    pub fn again(place: Place, label: Label) -> Self {
        let page = if place.login.is_some() { Page::Joined(place) } else { Page::Saved(place) };
        Self::known(page, label)
    }

    /// The form with all that is saved.
    pub fn edit(place: Place, label: Label) -> Self {
        if place.login.is_some() {
            return Self::again(place, label);
        }
        Self::known(Page::Editing(place), label)
    }

    fn known(page: Page, label: Label) -> Self {
        let form = Form::with_label(label.clone());
        Self { page, form, old_label: label, is_known: true, ..Self::default() }
    }

    pub fn show(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Answer> {
        match finished(&mut self.opening) {
            Some(Ok(Step::Open(cloud, problem))) => {
                // An empty form must not take the label of a database that is in the list already.
                let label = (self.form.label != self.old_label).then(|| self.form.label.clone());
                return Some(Answer::Open(cloud, label, problem));
            }
            Some(Ok(Step::Saved(place))) => {
                return Some(Answer::Save(place, self.form.label.clone()));
            }
            Some(Ok(Step::Read(secrets))) => self.read(ui, programs, secrets),
            Some(Ok(Step::Locked)) => (self.is_locked, self.has_focus) = (true, false),
            Some(Err(failed)) => self.failed(failed),
            None => {}
        }
        match finished(&mut self.signing_in) {
            // A saved connection then starts again by itself.
            Some(Ok(())) => self.error = None,
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        match &self.page {
            Page::Form => self.show_form(ui, programs),
            Page::Joined(place) => self.show_joined(ui, &place.clone(), programs),
            Page::Saved(place) | Page::Editing(place) => {
                self.show_saved(ui, &place.clone(), programs)
            }
            Page::Trust(trying, unknown) => {
                self.show_trust(ui, trying.clone(), &unknown.clone(), programs)
            }
        }
    }

    /// The secrets of a saved connection are there, or nobody saved them.
    fn read(&mut self, ui: &Ui, programs: &Programs, secrets: Option<Secrets>) {
        let label = self.form.label.clone();
        match (&self.page, secrets) {
            (Page::Saved(place), Some(secrets)) => {
                let trying = Trying { place: place.clone(), secrets, keeps: true, trust: None };
                self.connect(ui, programs, trying);
            }
            (Page::Saved(place) | Page::Editing(place), secrets) => {
                self.form = Form::of(place, label, secrets);
                self.page = Page::Form;
            }
            _ => {}
        }
    }

    fn failed(&mut self, Failed { refused, trying }: Failed) {
        match (refused.unknown, trying) {
            (Some(Unknown::Secret { question }), Some(trying)) => {
                let label = self.form.label.clone();
                let keeps = trying.keeps;
                self.form = Form::of(&trying.place, label, Some(trying.secrets));
                self.form.keeps = keeps;
                self.error = Some(format!(
                    "SSH needs an answer, or refused the one that it got: {question}"
                ));
                self.page = Page::Form;
            }
            (Some(unknown), Some(trying)) => self.page = Page::Trust(trying, unknown),
            _ => self.error = Some(refused.text),
        }
    }

    /// The answer of the server decides if the app saves the secrets.
    fn connect(&mut self, ui: &Ui, programs: &Programs, trying: Trying) {
        self.error = None;
        self.connecting = Connecting::default();
        let (ctx, programs) = (ui.ctx().clone(), programs.clone());
        let connecting = self.connecting.clone();
        self.opening = Some(Task::start(ui.ctx(), move || {
            let Trying { place, secrets, keeps, trust } = &trying;
            let trust = trust.as_deref();
            let cloud =
                Cloud::open(&ctx, &programs.honk, place.clone(), secrets, trust, &connecting);
            match cloud {
                Ok(cloud) => {
                    let place = cloud.place();
                    let saved = match keeps {
                        true => programs.vault.save(place, secrets),
                        false => programs.vault.remove(place),
                    };
                    Ok(Step::Open(Box::new(cloud), saved.err()))
                }
                Err(refused) => Err(Failed { refused, trying: Some(Box::new(trying)) }),
            }
        }));
    }

    fn show_form(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Answer> {
        if !self.is_known {
            self.list(ui, programs);
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            ui.horizontal(|ui| {
                heading(
                    ui,
                    if self.is_known {
                        "Edit the connection"
                    } else {
                        "Connect to a cloud database"
                    },
                );
                let help = "How to set this up. Opens the guide in your browser";
                if icon_button(ui, icon::QUESTION, help).clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(GUIDE));
                }
            });
            ui.add_space(8.0);
            let is_connecting = self.opening.is_some();
            if !is_connecting && let Some(place) = self.show_listed(ui) {
                self.page = Page::Joined(place);
                self.error = None;
            }
            // The buttons stay in the window, also in a small one.
            let room = ROOM + if self.error.is_some() { ERROR } else { 0.0 };
            let height = (ui.ctx().content_rect().height() - room).max(160.0);
            let fields = ScrollArea::vertical().id_salt("fields").max_height(height);
            let enter = fields
                .show(ui, |ui| ui.add_enabled_ui(!is_connecting, |ui| self.form.show(ui)).inner);
            let enter = enter.inner;
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                // The text of ssh can be long, and the buttons stay in the window.
                ScrollArea::vertical()
                    .id_salt("error")
                    .max_height(100.0)
                    .show(ui, |ui| problem(ui, error));
            }
            self.show_help(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if is_connecting {
                    ui.spinner();
                    ui.label("Connecting");
                } else if button(ui, icon::PLUGS_CONNECTED, "Connect", Look::Main).clicked()
                    || enter
                {
                    self.start(ui, programs, true);
                } else if button(ui, icon::CHECK, "Save", Look::Quiet).clicked() {
                    self.start(ui, programs, false);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    self.stop();
                    answer = Some(Answer::Cancel);
                }
            });
        });
        answer
    }

    /// Connects, or only saves what is in the form.
    fn start(&mut self, ui: &Ui, programs: &Programs, connects: bool) {
        let (place, secrets) = match self.form.place() {
            Ok(parts) => parts,
            Err(error) => {
                self.error = Some(error.into());
                return;
            }
        };
        let keeps = self.form.keeps;
        if connects {
            return self.connect(ui, programs, Trying { place, secrets, keeps, trust: None });
        }
        self.error = None;
        let vault = programs.vault.clone();
        self.opening = Some(Task::start(ui.ctx(), move || {
            if keeps {
                vault.save(&place, &secrets)?;
            } else {
                vault.remove(&place)?;
            }
            Ok(Step::Saved(place))
        }));
    }

    /// Opens a saved connection, or reads it for the form.
    fn show_saved(&mut self, ui: &mut Ui, place: &Place, programs: &Programs) -> Option<Answer> {
        if self.opening.is_none() && self.signing_in.is_none() && self.error.is_none() {
            let (vault, place) = (programs.vault.clone(), place.clone());
            self.opening = Some(Task::start(ui.ctx(), move || Ok(Step::Read(vault.read(&place)?))));
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_max_width(WIDTH + 40.0);
            heading(ui, "Connect");
            ui.label(RichText::new(shown(&place.shown())).color(palette(ui).muted));
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("error")
                    .max_height(200.0)
                    .show(ui, |ui| problem(ui, error));
            }
            self.show_help(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if self.opening.is_some() {
                    ui.spinner();
                    ui.label("Connecting");
                } else {
                    // The next frame starts it.
                    if button(ui, icon::ARROW_CLOCKWISE, "Try again", Look::Main).clicked() {
                        self.error = None;
                        ui.ctx().request_repaint();
                    }
                    if button(ui, icon::PENCIL_SIMPLE, "Edit connection", Look::Quiet).clicked() {
                        self.error = None;
                        self.page = match self.page {
                            // Its secrets cannot be read, so the person gives them again.
                            Page::Editing(_) => {
                                self.form = Form::of(place, self.form.label.clone(), None);
                                Page::Form
                            }
                            _ => Page::Editing(place.clone()),
                        };
                        ui.ctx().request_repaint();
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

    /// The way out of an error of the tunnel of Google, without a terminal.
    fn show_help(&mut self, ui: &mut Ui) {
        if self.signing_in.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Sign in on the page in your browser");
            });
            return;
        }
        match self.error.as_deref().and_then(Help::of) {
            Some(Help::Install) => {
                if button(ui, icon::ARROW_SQUARE_OUT, "Get Google's program", Look::Quiet).clicked()
                {
                    ui.ctx().open_url(OpenUrl::new_tab(google::INSTALL));
                }
            }
            Some(Help::SignIn)
                if button(ui, icon::SIGN_IN, "Sign in to Google", Look::Quiet).clicked() =>
            {
                let signing = self.signing.clone();
                self.signing_in = Some(Task::start(ui.ctx(), move || google::sign_in(&signing)));
            }
            Some(Help::SignIn) | None => {}
        }
    }

    /// Asks one time about a computer or a server that this one does not know.
    fn show_trust(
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

    fn stop(&mut self) {
        self.connecting.stop();
        self.signing.stop();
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
                ScrollArea::vertical().id_salt("ring").max_height(150.0).show(ui, |ui| {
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
            let secrets = match programs.ring.open(&programs.honk, &place, password.as_ref())? {
                Opened::Token(token) => Secrets { token, ssh: Zeroizing::default() },
                Opened::Locked => return Ok(Step::Locked),
            };
            let cloud = Cloud::open(&ctx, &programs.honk, place, &secrets, None, &connecting)?;
            Ok(Step::Open(Box::new(cloud), None))
        }));
    }
}
