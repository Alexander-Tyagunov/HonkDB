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
mod stream;
#[cfg(test)]
mod tests;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Command {
    /// Send the finished pages of live views to their readers, at a port of their own
    Serve(port::Args),
}

pub fn run(command: &Command) -> Result<()> {
    match command {
        Command::Serve(args) => port::run(args),
    }
}
