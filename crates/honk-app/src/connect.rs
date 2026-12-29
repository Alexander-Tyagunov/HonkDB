//! The question for a database on a server: its host, its port and a token, with `ssh` when it is necessary.
//!
//! The person gives this one time. The place goes to the list of the databases, and the token and the password go to
//! [`crate::vault`]. After that, a click opens the database, also after the next start of the app. With the key ring,
//! the person types its password one time for all databases, see [`crate::ring`].
//!
//! `honk app-link` next to the app makes the connection.

use eframe::egui::{Label, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{Cloud, Connecting, Place, Refused, Secrets, Unknown, Wanted, shown};
use crate::connections::access::{NO_TOKEN, TOKEN_ENDED, user};
use crate::connections::errors::{self, UNKNOWN};
use crate::connections::google::{Machine, accept_key, plain};
use crate::connections::steps::Step as Part;
use crate::label::Label as Name;
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card, heading, icon_button, problem, sign};
use crate::web_view::Programs;

mod access;
mod fields;
mod form;
mod joined;
mod page;
mod picker;
mod progress;
mod search;
mod store;
mod trust;
mod tunnel;

use form::{Form, WIDTH, Way};
use store::{MOVED, Note, Stored};
use tunnel::{SignIn, is_signed_out};

#[derive(Default)]
pub struct Connect {
    page: Page,
    form: Form,
    old_label: Name,
    /// What came from the store, until the person gives new secrets.
    stored: Option<Stored>,
    note: Note,
    /// The app knows this place already. The one from before stays until the new one is good.
    is_known: bool,
    /// What the person had to do in the last frame.
    missing: Option<&'static str>,
    error: Option<String>,
    has_focus: bool,
    opening: Option<Task<Result<Step, Failed>>>,
    connecting: Connecting,
    /// The place on the way. Then the app shows the parts of the connection, and no form.
    going: Option<Place>,
    /// The height of all that was under the fields in the last frame.
    below: f32,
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
    wanted: Wanted,
    keeps: bool,
    /// Google must accept a key of this computer first.
    machine: Option<Machine>,
}

impl Trying {
    fn new(place: Place, secrets: Secrets) -> Self {
        let wanted = Wanted { place, secrets, trust: None, makes: None };
        Self { wanted, keeps: true, machine: None }
    }

    /// A new token for a connection whose old one ended.
    fn again(place: Place, form: &Form) -> Self {
        let mut trying =
            Self::new(place, Secrets { token: Zeroizing::default(), ssh: form.secret.clone() });
        trying.wanted.makes = Some(user());
        trying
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
    Open(Box<Cloud>, Option<Name>, Option<String>),
    /// It is saved, and not open.
    Save(Place, Name),
    Cancel,
}

impl Connect {
    /// A place that the app knows. It opens at once when its secrets are saved.
    pub fn again(place: Place, label: Name) -> Self {
        let page = if place.login.is_some() { Page::Joined(place) } else { Page::Saved(place) };
        Self::known(page, label)
    }

    /// The form with all that is saved.
    pub fn edit(place: Place, label: Name) -> Self {
        if place.login.is_some() {
            return Self::again(place, label);
        }
        Self::known(Page::Editing(place), label)
    }

    fn known(page: Page, label: Name) -> Self {
        let form = Form::with_label(label.clone());
        Self { page, form, old_label: label, is_known: true, ..Self::default() }
    }

    pub fn show(&mut self, ui: &mut Ui, programs: &Programs) -> Option<Answer> {
        let end = finished(&mut self.opening);
        if end.is_some() {
            self.going = None;
        }
        match end {
            Some(Ok(Step::Open(cloud, problem))) => {
                progress::keep(ui, cloud.place(), self.connecting.steps.all());
                // An empty form must not take the label of a database that is in the list already.
                let label = (self.form.label != self.old_label).then(|| self.form.label.clone());
                return Some(Answer::Open(cloud, label, problem));
            }
            Some(Ok(Step::Saved(place))) => {
                return Some(Answer::Save(place, self.form.label.clone()));
            }
            Some(Ok(Step::Read(secrets))) => self.read(ui, programs, secrets),
            Some(Ok(Step::Locked)) => (self.is_locked, self.has_focus) = (true, false),
            Some(Err(failed)) => self.failed(ui, failed),
            None => {}
        }
        match self.sign_in.end() {
            // A saved connection then starts again by itself.
            Some(Ok(())) => self.error = None,
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if let Some(place) = self.going.clone() {
            return self.show_progress(ui, &place);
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
        if let (Page::Saved(place) | Page::Editing(place), Some(secrets)) = (&self.page, &secrets) {
            self.stored = Some(Stored::new(place, secrets));
        }
        match (&self.page, secrets) {
            (Page::Saved(place), Some(secrets)) => {
                let trying = Trying::new(place.clone(), secrets);
                self.connect(ui, programs, trying);
            }
            (Page::Saved(place) | Page::Editing(place), secrets) => {
                self.form = Form::of(place, label, secrets);
                self.page = Page::Form;
            }
            _ => {}
        }
    }

    fn failed(&mut self, ui: &Ui, Failed { refused, trying }: Failed) {
        // The next try from the form must not add a second user.
        if let (Page::Form, Some(trying)) = (&self.page, &trying) {
            self.form.learn(&trying.wanted);
        }
        match (refused.unknown, trying) {
            (Some(Unknown::Secret { question, key }), Some(trying)) => {
                if !matches!(self.page, Page::Form) {
                    let label = self.form.label.clone();
                    let Wanted { place, secrets, .. } = trying.wanted;
                    self.form = Form::of(&place, label, Some(secrets));
                    self.form.keeps = trying.keeps;
                }
                // The password of a machine of Google is there.
                self.form.is_open |= self.form.way == Some(Way::Cloud);
                self.error = Some(errors::question(&question, key.as_deref()));
                self.page = Page::Form;
            }
            (Some(unknown), Some(trying)) => self.page = Page::Trust(trying, unknown),
            (_, trying) => {
                // The texts of the systems for a name that nobody knows.
                let is_unknown = [UNKNOWN, "failed to lookup address", "No such host is known"]
                    .iter()
                    .any(|text| refused.text.contains(text));
                if is_unknown && matches!(self.page, Page::Form) {
                    // The person corrects it at its field.
                    self.form.is_unknown = true;
                    return;
                }
                let error = plain(refused.text);
                if is_signed_out(&error)
                    && matches!(self.page, Page::Form)
                    && self.form.way == Some(Way::Cloud)
                    && !self.form.by_hand
                {
                    let project = self.form.google.project.clone();
                    return self.form.picker.sign_out(ui, &project, error);
                }
                self.error = Some(error);
                // The same for the other pages.
                if let (Page::Access(old) | Page::Trust(old, _), Some(new)) =
                    (&mut self.page, trying)
                {
                    **old = *new;
                }
            }
        }
    }

    /// The answer of the server decides if the app saves the secrets.
    fn connect(&mut self, ui: &Ui, programs: &Programs, mut trying: Trying) {
        self.error = None;
        self.form.is_unknown = false;
        self.connecting = Connecting::default();
        self.connecting.steps.plan(trying.machine.is_some(), trying.wanted.makes.is_some());
        self.going = Some(trying.wanted.place.clone());
        let (ctx, programs) = (ui.ctx().clone(), programs.clone());
        let (connecting, signing) = (self.connecting.clone(), self.sign_in.signing());
        self.opening = Some(Task::start(ui.ctx(), move || {
            let work = |trying: &mut Trying| -> Result<Cloud, Refused> {
                if let Some(machine) = &trying.machine {
                    connecting.steps.begin(Part::Key);
                    let (user, key) = accept_key(machine, &signing)?;
                    connecting.steps.end(Part::Key);
                    trying.wanted.place = trying.wanted.place.clone().with_login(&user, key);
                    trying.machine = None;
                }
                Cloud::open(&ctx, &programs.honk, &mut trying.wanted, &connecting)
            };
            match work(&mut trying) {
                Ok(cloud) => {
                    let place = cloud.place();
                    let saved = match trying.keeps {
                        true => programs.vault.save(place, &trying.wanted.secrets),
                        false => programs.vault.remove(place, &programs.list),
                    };
                    Ok(Step::Open(Box::new(cloud), saved.err()))
                }
                Err(refused) => Err(Failed { refused, trying: Some(Box::new(trying)) }),
            }
        }));
    }

    /// Opens a saved connection, or reads it for the form.
    fn show_saved(&mut self, ui: &mut Ui, place: &Place, programs: &Programs) -> Option<Answer> {
        if self.opening.is_none() && !self.sign_in.is_running() && self.error.is_none() {
            let (programs, place) = (programs.clone(), place.clone());
            let read = move || Ok(Step::Read(programs.vault.read(&place, &programs.list)?));
            self.opening = Some(Task::start(ui.ctx(), read));
        }
        let mut answer = None;
        card(ui, |ui| {
            ui.set_width(WIDTH);
            let is_connecting = self.opening.is_some();
            heading(ui, if is_connecting { "Connecting" } else { "There is no connection" });
            let text = RichText::new(shown(&place.shown())).color(palette(ui).muted);
            ui.add(Label::new(text).wrap());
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
                    ui.label("Reading what you saved");
                } else {
                    // The next frame starts it.
                    let look = if self.needs_sign_in() { Look::Quiet } else { Look::Main };
                    if button(ui, icon::ARROW_CLOCKWISE, "Try again", look).clicked() {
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

    /// Only the sign-in helps now, so no other button stands out.
    fn needs_sign_in(&self) -> bool {
        self.sign_in.is_running() || self.error.as_deref().is_some_and(is_signed_out)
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
        let has_none = self.error.as_deref().is_some_and(|error| error.contains(NO_TOKEN));
        if has_none
            && matches!(self.page, Page::Form)
            && button(ui, icon::KEY, "Enter a token", Look::Quiet).clicked()
        {
            (self.form.is_open, self.form.wants_token) = (true, true);
        }
        if is_over
            && let Some(place) = place.filter(|place| place.way().0.is_some()).cloned()
            && button(ui, icon::KEY, "Get a new access", Look::Main).clicked()
        {
            self.error = None;
            self.page = Page::Access(Box::new(Trying::again(place, &self.form)));
        }
    }

    fn stop(&mut self) {
        self.connecting.stop();
        self.sign_in.stop();
    }
}
