//! The connection of the program `ssh` to the computer of the server, on Windows, see [`super::pipe`].
//! HonkDB has no code for SSH: the program of the system knows the keys, the agent and the settings of the
//! person, and checks the other computer.

use std::sync::Arc;

use anyhow::Result;
use rustls::pki_types::CertificateDer;

use super::host::Host;
pub use super::options::Questions;
use super::pipe::{Way, can_ask, find_ssh};
use crate::console::has_terminal;
use crate::folder::Folder;

pub struct Tunnel {
    way: Arc<Way>,
    /// For the start page of the Web view.
    pub folder: Folder,
}

impl Tunnel {
    pub fn open(
        host: Host,
        port: u16,
        cert: Option<CertificateDer<'static>>,
        questions: Questions,
    ) -> Result<Self> {
        let folder = Folder::of_command()?;
        let asks = can_ask(questions, has_terminal());
        Ok(Self { way: Way::open(find_ssh()?, (host, port), cert, asks)?, folder })
    }

    pub fn way(&self) -> Arc<Way> {
        Arc::clone(&self.way)
    }

    pub fn is_over(&mut self) -> bool {
        self.way.is_over()
    }

    /// Waits for the end of the connection.
    pub async fn end(&mut self) {
        self.way.end().await;
    }

    pub fn lost(&self) -> anyhow::Error {
        self.way.lost()
    }
}
