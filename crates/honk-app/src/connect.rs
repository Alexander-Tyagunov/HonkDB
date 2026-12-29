//! The question for a database on a server: its host, its port and a token, with `ssh` when it is necessary.
//!
//! The person gives this one time. The place goes to the list of the databases, and the token and the password go to
//! [`crate::vault`]. After that, a click opens the database, also after the next start of the app. With the key ring,
//! the person types its password one time for all databases, see [`crate::ring`].
//!
//! `honk app-link` next to the app makes the connection.

use eframe::egui::{OpenUrl, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{Cloud, Connecting, Place, Refused, Secrets, Unknown, add_user, shown};
use crate::connections::Proxy;
use crate::connections::access::user;
use crate::connections::errors::UNKNOWN;
use crate::connections::google::{Machine, accept_key, plain};
use crate::label::Label;
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, icon_button, problem};
use crate::web_view::Programs;

mod access;
mod form;
mod joined;
mod tunnel;

use form::{Form, WIDTH};
use tunnel::SignIn;

/// How to get from nothing to a database in this window.
const GUIDE: &str = "https://honkdb.com/docs/server#in-the-desktop-app";
/// The height of the title, the buttons and the space around them.
const ROOM: f32 = 250.0;
/// A part of the text of `honk app-link` and of [`crate::cloud`].
const TOKEN_ENDED: &str = "does not accept this token";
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
    /// The sign-in to Google in the browser, for a tunnel of Google Cloud.
    sign_in: SignIn,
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
    /// The app says what it will change on the server.
    Access(Box<Trying>),
}

/// What the app connects to.
#[derive(Clone)]
struct Trying {
    place: Place,
    secrets: Secrets,
    keeps: bool,
    /// The key of a new computer that the person accepted.
    trust: Option<String>,
    /// The new user that gets a token first, because the person has none.
    makes: Option<String>,
    /// Google must accept a key of this computer first.
    machine: Option<Machine>,
}

impl Trying {
    /// The form with what the person wrote.
    fn form(&self, label: Label) -> Form {
        let mut form = Form::of(&self.place, label, Some(self.secrets.clone()));
        form.keeps = self.keeps;
        form
    }

    /// A new token for a connection whose old one ended.
    fn again(place: Place, form: &Form) -> Self {
        let secrets = Secrets { token: Zeroizing::default(), ssh: form.secret.clone() };
        let makes = Some(user());
        Self { place, secrets, keeps: true, trust: None, makes, machine: None }
    }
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
        match self.sign_in.end() {
            // A saved connection then starts again by itself.
            Some(Ok(())) => self.error = None,
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        match &self.page {
            Page::Form => self.show_form(ui, programs),
            Page::Access(trying) => self.show_access(ui, &trying.clone(), programs),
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
                let trying = Trying {
                    place: place.clone(),
                    secrets,
                    keeps: true,
                    trust: None,
                    makes: None,
                    machine: None,
                };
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
            (_, trying) => {
                // The texts of the systems for a name that nobody knows.
                let is_unknown = [UNKNOWN, "failed to lookup address", "No such host is known"]
                    .iter()
                    .any(|text| refused.text.contains(text));
                if let (true, Some(trying), Page::Access(_) | Page::Form) =
                    (is_unknown, &trying, &self.page)
                {
                    // The person corrects it at its field.
                    if let Page::Access(_) = self.page {
                        self.form = trying.form(self.form.label.clone());
                        self.page = Page::Form;
                    }
                    self.form.is_unknown = true;
                    return;
                }
                self.error = Some(plain(refused.text));
                // A token that is there stays, so the next try adds no second user.
                match (&mut self.page, trying) {
                    (Page::Access(old), Some(new)) => **old = *new,
                    (Page::Trust(old, _), Some(new)) => **old = *new,
                    _ => {}
                }
            }
        }
    }

    /// The answer of the server decides if the app saves the secrets.
    fn connect(&mut self, ui: &Ui, programs: &Programs, mut trying: Trying) {
        self.error = None;
        self.form.is_unknown = false;
        self.connecting = Connecting::default();
        let (ctx, programs) = (ui.ctx().clone(), programs.clone());
        let (connecting, signing) = (self.connecting.clone(), self.sign_in.signing());
        self.opening = Some(Task::start(ui.ctx(), move || {
            if let Some(machine) = &trying.machine {
                match accept_key(machine, &signing) {
                    Ok((user, key)) => {
                        trying.place = trying.place.with_login(&user, key);
                        trying.machine = None;
                    }
                    Err(error) => {
                        let refused = error.into();
                        return Err(Failed { refused, trying: Some(Box::new(trying)) });
                    }
                }
            }
            // Google proved who has the other end of its tunnel, so nobody has to compare the key of a new computer.
            let takes_new = matches!(trying.place.proxy(), Some(Proxy::Google(_)));
            let new_key = |refused: &Refused| match &refused.unknown {
                Some(Unknown::Computer { fingerprint, .. }) if takes_new => {
                    Some(fingerprint.clone())
                }
                _ => None,
            };
            if let Some(user) = &trying.makes {
                let Trying { place, secrets, trust, .. } = &trying;
                let make = |trust: Option<&str>| {
                    add_user(&programs.honk, place, secrets, trust, user, &connecting)
                };
                let made = match make(trust.as_deref()) {
                    Err(refused) if new_key(&refused).is_some() => {
                        make(new_key(&refused).as_deref())
                    }
                    made => made,
                };
                match made {
                    Ok(token) => (trying.secrets.token, trying.makes) = (token, None),
                    Err(refused) => {
                        return Err(Failed { refused, trying: Some(Box::new(trying)) });
                    }
                }
            }
            let Trying { place, secrets, keeps, trust, .. } = &trying;
            let open = |trust: Option<&str>| {
                Cloud::open(&ctx, &programs.honk, place.clone(), secrets, trust, &connecting)
            };
            let cloud = match open(trust.as_deref()) {
                Err(refused) if new_key(&refused).is_some() => open(new_key(&refused).as_deref()),
                cloud => cloud,
            };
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
        let machine = self.form.new_machine();
        if connects && (secrets.token.is_empty() || machine.is_some()) {
            let makes = secrets.token.is_empty().then(user);
            let trying = Trying { place, secrets, keeps, trust: None, makes, machine };
            (self.page, self.error) = (Page::Access(Box::new(trying)), None);
            return;
        }
        if connects {
            return self.connect(
                ui,
                programs,
                Trying { place, secrets, keeps, trust: None, makes: None, machine: None },
            );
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
        if self.opening.is_none() && !self.sign_in.is_running() && self.error.is_none() {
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

    /// The way out of some errors, without a terminal.
    fn show_help(&mut self, ui: &mut Ui) {
        self.sign_in.show(ui, self.error.as_deref());
        // A token ends after its days. The owner of the server gets a new one here.
        let place = match &self.page {
            Page::Saved(place) | Page::Editing(place) => Some(place),
            Page::Form => self.form.old.as_ref(),
            _ => None,
        };
        let is_over = self.error.as_deref().is_some_and(|error| error.contains(TOKEN_ENDED));
        if is_over
            && let Some(place) = place.filter(|place| place.way().0.is_some()).cloned()
            && button(ui, icon::KEY, "Get a new access", Look::Main).clicked()
        {
            self.error = None;
            self.page = Page::Access(Box::new(Trying::again(place, &self.form)));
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
        self.sign_in.stop();
    }
}
