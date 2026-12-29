//! What the form does with the store for the secrets, see [`crate::vault`].

use eframe::egui::{RichText, Ui};

use crate::connections::{Known, Place, Secrets, Vault};
use crate::known::Key;
use crate::task::{Task, finished};
use crate::theme::palette;

pub const MOVED: &str = "The address or the tunnel is another one now, so the saved token and password do not go there. \
                         Give them again, and then press the button again.";

/// The secrets of a saved connection, and the one connection that they are for.
pub struct Stored {
    key: Key,
    secrets: Secrets,
}

impl Stored {
    pub fn new(place: &Place, secrets: &Secrets) -> Self {
        Self { key: server(place), secrets: secrets.clone() }
    }

    /// Whether a saved secret would go to a connection that the person did not save it for.
    pub fn is_for_another(&self, place: &Place, secrets: &Secrets) -> bool {
        let is_saved = |new: &str, saved: &str| !new.is_empty() && new == saved;
        self.key != server(place)
            && (is_saved(&secrets.token, &self.secrets.token)
                || is_saved(&secrets.ssh, &self.secrets.ssh))
    }
}

/// The server behind a place. Another user of `ssh` comes to the same one.
fn server(place: &Place) -> Key {
    let mut key = Known::Cloud(place.clone()).key();
    if let Key::Cloud { ssh: Some(ssh), .. } = &mut key {
        *ssh = ssh.rsplit('@').next().unwrap_or_default().to_owned();
    }
    key
}

/// Says when this computer has no store for passwords. To look can take time.
#[derive(Default)]
pub struct Note {
    looking: Option<Task<Option<String>>>,
    text: Option<Option<String>>,
}

impl Note {
    pub fn show(&mut self, ui: &mut Ui, vault: &Vault) {
        if let Some(text) = finished(&mut self.looking) {
            self.text = Some(text);
        }
        if self.text.is_none() && self.looking.is_none() {
            let vault = vault.clone();
            self.looking = Some(Task::start(ui.ctx(), move || vault.note()));
        }
        if let Some(Some(text)) = &self.text {
            ui.label(RichText::new(text).color(palette(ui).muted));
        }
    }
}
