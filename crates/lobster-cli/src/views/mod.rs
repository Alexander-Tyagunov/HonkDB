//! Live views: charts of a database for other people, from the computer of the database.
//!
//! Two programs with two users do the work, so a defect at the open port cannot reach the data:
//!
//! 1. `lobster serve --views DIR` has the database. It makes finished pages by a clock and puts them
//!    on a [`Shelf`](lobster_views::Shelf).
//! 2. `lobster views serve --from DIR` has the [`port`] for readers. It sends the pages, and knows
//!    nothing else.
//!
//! Nothing listens until the owner starts the second program.

mod port;
mod share;
mod stream;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use lobster_core::Date;
use lobster_views::{Id, View, Views};

use crate::term::line;

#[derive(Subcommand)]
pub enum Command {
    /// Send the finished pages of live views to their readers, at a port of their own
    Serve(port::Args),
    /// Show the live views of a database. The apps show more: the time of the numbers, and problems
    List {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
    /// Stop a live view. Its page is gone within some seconds, also while a server runs
    Stop {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        id: String,
    },
    /// Stop a live view and forget it
    Remove {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        id: String,
    },
}

pub fn run(command: &Command) -> Result<()> {
    match command {
        Command::Serve(args) => port::run(args),
        Command::List { db } => list(db),
        Command::Stop { db, id } => {
            Views::of(db).stop(&read_id(id)?, "Stopped by its owner.")?;
            Ok(line(format_args!("stopped {id}"))?)
        }
        Command::Remove { db, id } => {
            Views::of(db).remove(&read_id(id)?)?;
            Ok(line(format_args!("removed {id}"))?)
        }
    }
}

fn list(db: &Path) -> Result<()> {
    let views = Views::of(db).all()?;
    if views.is_empty() {
        line(format_args!("there are no live views"))?;
    }
    for View { id, draft, last_day, stopped, .. } in views {
        let day = last_day.and_then(|day| Date::from_days(day.into()));
        let end = match (stopped, day) {
            (Some(_), _) => "stopped".to_owned(),
            (None, Some(day)) => format!("until {day}"),
            (None, None) => "no end".to_owned(),
        };
        line(format_args!("{id}  {end}  {}", draft.title))?;
    }
    Ok(())
}

fn read_id(id: &str) -> Result<Id> {
    Id::read(id).context("this is not the name of a live view. lobster views list shows them")
}
