//! What a person needs for the tunnel of Google Cloud when something is missing: Google's program, or a sign-in.

use eframe::egui::{OpenUrl, Ui};
use egui_phosphor::regular as icon;

use crate::connections::google::{self, Help, INSTALL, Signing};
use crate::task::{Task, finished};
use crate::ui::{Look, button, waiting};

/// Where the names are in the console of Google Cloud.
pub const WHERE: &str = "In the Google Cloud console, Compute Engine > VM instances shows the name and the zone of the \
                         machine. The list of projects at the top of the page has the project ID.";

/// The link to Google's installers, when an error is about them.
pub fn show_install(ui: &mut Ui, error: &str) {
    if Help::of(error) == Some(Help::Install)
        && button(ui, icon::ARROW_SQUARE_OUT, "Get Google's program", Look::Quiet).clicked()
    {
        ui.ctx().open_url(OpenUrl::new_tab(INSTALL));
    }
}

/// Whether an error goes away with a sign-in.
pub fn is_signed_out(error: &str) -> bool {
    Help::of(error) == Some(Help::SignIn)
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
        if is_signed_out(error)
            && button(ui, icon::SIGN_IN, "Sign in to Google", Look::Main).clicked()
        {
            let signing = self.signing.clone();
            self.running = Some(Task::start(ui.ctx(), move || google::sign_in(&signing)));
        }
    }
}
