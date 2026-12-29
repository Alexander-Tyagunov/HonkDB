//! The fields for the tunnel of Google Cloud, for a server without a public address, and the way to fill them from the
//! account of the person. Each other server needs none of this.

use eframe::egui::{OpenUrl, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

use crate::connections::google::{self, Google, Help, INSTALL, Machine, Machines, Signing};
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button, problem};

/// Where the names are in the console of Google Cloud.
pub const WHERE: &str = "In the Google Cloud console, Compute Engine > VM instances shows the name and the zone of the \
                         machine. The list of projects at the top of the page has the project ID.";

/// The list of the machines that the account can see.
#[derive(Default)]
pub struct Picker {
    listing: Option<Task<Result<Machines, String>>>,
    found: Option<Machines>,
    error: Option<String>,
    signing: Signing,
}

impl Drop for Picker {
    /// Google's program would wait for the page in the browser for ever.
    fn drop(&mut self) {
        self.signing.stop();
    }
}

impl Picker {
    /// Whether the machines of the account are there, so that the person can select one.
    pub fn has_list(&self) -> bool {
        self.found.as_ref().is_some_and(|found| !found.all.is_empty())
    }

    /// Returns the machine that the person selects. The only one is selected at once. `current` is the one of the form.
    pub fn show(&mut self, ui: &mut Ui, current: &Machine) -> Option<Machine> {
        let mut selected = None;
        let mut is_first = false;
        match finished(&mut self.listing) {
            Some(Ok(found)) => {
                if let [only] = &*found.all {
                    selected = Some(only.clone());
                }
                is_first = true;
                self.found = Some(found);
            }
            Some(Err(error)) => self.error = Some(google::plain(error)),
            None => {}
        }
        let muted = palette(ui).muted;
        if self.listing.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for your machines. If Google opens a page in your browser, sign in there");
            });
            return None;
        }
        if let Some(error) = &self.error {
            problem(ui, error);
            show_install(ui, error);
        }
        let mut is_new = false;
        if let Some(found) = &self.found {
            ui.label(RichText::new(format!("Signed in as {}", found.account)).color(muted));
            if found.all.is_empty() {
                ui.label("This account has no machine that runs.");
            }
            if found.all.len() > 1 {
                ui.label("Select your server:");
            }
            let chosen = selected.as_ref().unwrap_or(current).clone();
            let list = ScrollArea::vertical().id_salt("machines").max_height(130.0);
            let list = list.show(ui, |ui| {
                for machine in &found.all {
                    ui.horizontal(|ui| {
                        if ui.radio(*machine == chosen, &machine.name).clicked() {
                            selected = Some(machine.clone());
                        }
                        let Google { project, zone } = &machine.google;
                        ui.label(RichText::new(format!("{zone}, {project}")).color(muted));
                    });
                }
            });
            if is_first {
                // In a small window, the list can be under the edge.
                ui.scroll_to_rect(list.inner_rect, None);
            }
            is_new = true;
        } else if !current.name.is_empty() {
            let Machine { name, google: Google { project, zone } } = current;
            ui.label(format!("Your server: {name}"));
            ui.label(RichText::new(format!("{zone}, {project}")).color(muted));
        }
        let name = if is_new {
            "Use another account"
        } else {
            "Sign in with Google and select your server"
        };
        if button(ui, icon::SIGN_IN, name, Look::Quiet).clicked() {
            (self.found, self.error) = (None, None);
            let signing = self.signing.clone();
            self.listing = Some(Task::start(ui.ctx(), move || google::machines(&signing, is_new)));
        }
        selected
    }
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
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Sign in on the page in your browser");
            });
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
