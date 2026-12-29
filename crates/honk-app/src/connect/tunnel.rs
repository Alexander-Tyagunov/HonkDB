//! The machines of a person in Google Cloud, for a server without a public address. Each other server needs none of this.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use eframe::egui::{Id, Label, OpenUrl, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use crate::connections::google::{self, Google, Help, INSTALL, Machine, Machines, Signing};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, card_frame, choice, problem, sign, waiting};

/// Where the names are in the console of Google Cloud.
pub const WHERE: &str = "In the Google Cloud console, Compute Engine > VM instances shows the name and the zone of the \
                         machine. The list of projects at the top of the page has the project ID.";

/// The list of the machines that the account can see.
#[derive(Default)]
pub struct Picker {
    listing: Option<Task<Result<Machines, String>>>,
    /// What the search has so far. It ends when this goes away.
    part: Arc<Mutex<Option<Machines>>>,
    found: Option<Machines>,
    error: Option<String>,
    signing: Signing,
    /// The person wants another machine than the selected one.
    is_open: bool,
}

impl Drop for Picker {
    /// Google's program would wait for the page in the browser for ever.
    fn drop(&mut self) {
        self.signing.stop();
    }
}

/// The last list, for the next form. Google's program needs seconds for it.
fn kept() -> Id {
    Id::unique("the machines of Google")
}

impl Picker {
    /// Whether the machines of the account are there, so that the person can select one.
    pub fn has_list(&self) -> bool {
        let part = self.part.lock().unwrap_or_else(PoisonError::into_inner);
        self.found.as_ref().or(part.as_ref()).is_some_and(|found| !found.all.is_empty())
    }

    /// Whether Google's program is not on this computer.
    pub fn needs_program(&self) -> bool {
        self.error.as_deref().and_then(Help::of) == Some(Help::Install)
    }

    /// Whether the person selects another machine now.
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Whether the person only has to wait.
    pub fn is_looking(&self) -> bool {
        self.listing.is_some()
    }

    /// Asks Google for the machines. With `is_new`, the person first signs in with another account.
    pub fn look(&mut self, ui: &Ui, is_new: bool) {
        (self.found, self.error, self.part) = (None, None, Arc::default());
        let (ctx, signing) = (ui.ctx().clone(), self.signing.clone());
        let part = Arc::downgrade(&self.part);
        let tell = move |found: &Machines| {
            let part = Weak::upgrade(&part);
            if let Some(part) = &part {
                *part.lock().unwrap_or_else(PoisonError::into_inner) = Some(found.clone());
                ctx.request_repaint();
            }
            part.is_some()
        };
        let work = move || google::machines(&signing, is_new, &tell);
        self.listing = Some(Task::start(ui.ctx(), work));
    }

    /// Returns the machine that the person selects. The only one is selected at once. `current` is the one of the form.
    pub fn show(&mut self, ui: &mut Ui, current: &Machine, by_hand: &mut bool) -> Option<Machine> {
        let mut selected = None;
        match finished(&mut self.listing) {
            Some(Ok(found)) => {
                if let ([only], "") = (&*found.all, current.name.as_str()) {
                    selected = Some(only.clone());
                }
                ui.data_mut(|data| data.insert_temp(kept(), found.clone()));
                self.found = Some(found);
            }
            Some(Err(error)) => self.error = Some(google::plain(error)),
            None => {}
        }
        let chosen = selected.as_ref().unwrap_or(current).clone();
        if !chosen.name.is_empty() && !self.is_open {
            self.show_chosen(ui, &chosen);
            return selected;
        }
        if self.listing.is_none() && self.found.is_none() && self.error.is_none() {
            // The list from before is there at once, and a button looks again.
            self.found = ui.data(|data| data.get_temp(kept()));
            if self.found.is_none() {
                self.look(ui, false);
            }
        }
        let is_looking = self.listing.is_some();
        if is_looking {
            waiting(
                ui,
                "Looking for your servers. If Google opens a page in your browser, sign in there.",
            );
        }
        if let Some(error) = &self.error {
            problem(ui, error);
            show_install(ui, error);
        }
        let part = self.part.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(found) = self.found.as_ref().or(part.as_ref()) {
            if found.all.is_empty() && !is_looking {
                ui.label("This account has no machine that runs.");
            } else if !found.all.is_empty() {
                ui.label("Select your server:");
            }
            let list = ScrollArea::vertical().id_salt("machines").max_height(190.0);
            list.show(ui, |ui| {
                for machine in &found.all {
                    let Google { project, zone } = &machine.google;
                    let place = format!("{zone}, {project}");
                    if choice(ui, icon::CLOUD, &machine.name, &place, *machine == chosen).clicked()
                    {
                        selected = Some(machine.clone());
                    }
                }
            });
            signed_in(ui, &found.account);
        }
        if !is_looking {
            let mut look = None;
            ui.horizontal_wrapped(|ui| {
                if button(ui, icon::ARROW_CLOCKWISE, "Look again", Look::Quiet).clicked() {
                    look = Some(false);
                }
                if !self.needs_program()
                    && button(ui, icon::SIGN_IN, "Use another account", Look::Quiet).clicked()
                {
                    look = Some(true);
                }
            });
            if let Some(is_new) = look {
                self.look(ui, is_new);
            }
        }
        if button(ui, icon::PENCIL_SIMPLE, "Enter the names by hand", Look::Ghost).clicked() {
            *by_hand = true;
        }
        if selected.is_some() {
            self.is_open = false;
        }
        selected
    }

    /// Nothing is left to do here, and it looks like that.
    fn show_chosen(&mut self, ui: &mut Ui, Machine { name, google }: &Machine) {
        let p = palette(ui);
        let frame = card_frame(p).inner_margin(12);
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                sign(ui, icon::CHECK_CIRCLE, 20.0, p.live);
                ui.vertical(|ui| {
                    ui.add(Label::new(RichText::new(name).size(15.0).strong()).wrap());
                    let Google { project, zone } = google;
                    let place = RichText::new(format!("{zone}, {project}")).color(p.muted);
                    ui.add(Label::new(place).wrap());
                    if let Some(found) = &self.found {
                        signed_in(ui, &found.account);
                    }
                    if button(ui, "", "Change the server", Look::Quiet).clicked() {
                        self.is_open = true;
                    }
                });
            });
        });
    }
}

fn signed_in(ui: &mut Ui, account: &str) {
    let text = RichText::new(format!("Signed in as {account}")).color(palette(ui).muted);
    ui.add(Label::new(text).wrap());
}

/// The link to Google's installers, when an error is about them.
fn show_install(ui: &mut Ui, error: &str) {
    if Help::of(error) == Some(Help::Install)
        && button(ui, icon::ARROW_SQUARE_OUT, "Get Google's program", Look::Quiet).clicked()
    {
        ui.ctx().open_url(OpenUrl::new_tab(INSTALL));
    }
}

/// The sign-in again, for a connection whose account ended.
#[derive(Default)]
pub struct SignIn {
    running: Option<Task<Result<(), String>>>,
    signing: Signing,
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.stop();
    }
}

impl SignIn {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The end of the sign-in.
    pub fn end(&mut self) -> Option<Result<(), String>> {
        finished(&mut self.running)
    }

    pub fn stop(&self) {
        self.signing.stop();
    }

    /// The same program can also accept a key.
    pub fn signing(&self) -> Signing {
        self.signing.clone()
    }

    /// The way out of an error of the tunnel, without a terminal.
    pub fn show(&mut self, ui: &mut Ui, error: Option<&str>) {
        if self.is_running() {
            waiting(ui, "Sign in on the page in your browser");
            return;
        }
        let Some(error) = error else { return };
        show_install(ui, error);
        if Help::of(error) == Some(Help::SignIn)
            && button(ui, icon::SIGN_IN, "Sign in to Google", Look::Quiet).clicked()
        {
            let signing = self.signing.clone();
            self.running = Some(Task::start(ui.ctx(), move || google::sign_in(&signing)));
        }
    }
}
