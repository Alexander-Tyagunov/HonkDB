//! `lobster charts`: keeps charts up to date as finished web pages in a folder.
//!
//! The database can stay in a private network. The pages have only the numbers that a chart shows, so
//! the owner can copy the folder to each place and decides there who can open it. This program knows
//! nothing about that place, and makes each page as if everybody could open it.
//!
//! 1. An app writes a prepared file, the same one as for `lobster frames`.
//! 2. `lobster charts add` checks it, shows all that goes out, asks, and saves a [`definition`].
//! 3. `lobster charts write` is the [`writer`]. It reads the numbers again and again, and changes the
//!    [`pages`]. It listens on no port, and it cannot write to the database.

mod commands;
mod definition;
mod pages;
#[cfg(test)]
mod tests;
mod writer;

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

use crate::frames::commands::ask_terminal;
use crate::frames::home;
use crate::web::user;
use commands::Origin;
use definition::Charts;

#[derive(clap::Args)]
pub struct Place {
    /// The private folder with the charts. Without it: .lobster/charts in your home folder
    #[arg(long)]
    folder: Option<PathBuf>,
}

impl Place {
    fn open(&self) -> Result<Charts> {
        match &self.folder {
            Some(folder) => Charts::open(folder),
            None => Charts::open(&home()?.join(".lobster").join("charts")),
        }
    }
}

#[derive(Subcommand)]
pub enum Command {
    /// Check a prepared file, show what goes out, and add the chart after a question
    Add {
        /// The name of the file without .json, here or in your folder for downloads
        name: String,
        #[command(flatten)]
        from: Origin,
        #[command(flatten)]
        place: Place,
    },
    /// Show all charts
    List {
        #[command(flatten)]
        place: Place,
    },
    /// Read a chart now, show its new names, and let them out after a question
    Names {
        id: String,
        #[command(flatten)]
        place: Place,
    },
    /// Remove a chart for ever. The writer then deletes its page
    Remove {
        id: String,
        #[command(flatten)]
        place: Place,
    },
    /// Keep the pages of all charts up to date, until you stop the program
    Write {
        /// The folder for the pages. It must be there, and only your user may change it
        #[arg(long)]
        to: PathBuf,
        #[command(flatten)]
        place: Place,
    },
}

pub fn run(command: Command) -> Result<()> {
    // Before all others, so root opens no file.
    user::check_start()?;
    let ask = &mut ask_terminal;
    match command {
        Command::Add { name, from, place } => {
            let downloads = home().ok().map(|home| home.join("Downloads"));
            commands::add(&place.open()?, &name, downloads.as_deref(), from, ask).map(drop)
        }
        Command::List { place } => commands::list(&place.open()?),
        Command::Names { id, place } => commands::names(&place.open()?, &id, ask),
        Command::Remove { id, place } => commands::remove(&place.open()?, &id),
        Command::Write { to, place } => writer::run(place.open()?, &to),
    }
}
