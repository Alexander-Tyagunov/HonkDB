//! The interactive shell, for a file or a server on another computer.

use std::io::{self, Write};
use std::ops::Range;

use anyhow::Result;
use lobster_core::{Database, Error, QueryOptions};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

use crate::{describe, table, term};

pub const MAX_ROWS: usize = 100;
const HELP: &str = "\
Write a query in LobsterQuery, for example:  orders | where total > 100 | sort -total | take 10
Stages: where  select  sort  take  skip  group ... | agg ...
.schema  show the collections    .help  show this text    .quit  leave";

/// Where the data come from.
pub trait Source {
    fn schema(&mut self) -> Result<String>;

    /// Prints the rows, or the error in the query. An error of this function ends the shell.
    fn query(&mut self, query: &str) -> Result<()>;
}

impl Source for &Database {
    fn schema(&mut self) -> Result<String> {
        Ok(describe::text(&self.read()?, true)?)
    }

    fn query(&mut self, query: &str) -> Result<()> {
        let options = QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() };
        match Database::query(self, query, &options) {
            Ok(result) => table::print(&result, &mut term::out())?,
            Err(Error::Input(error)) => print_error(query, error.span.clone(), &error)?,
            Err(error) => writeln!(term::out(), "error: {error}")?,
        }
        Ok(())
    }
}

pub fn run(source: &mut impl Source) -> Result<()> {
    term::line(format_args!("LobsterDB shell. Write .help for help."))?;
    let mut editor = DefaultEditor::new()?;
    loop {
        let line = match editor.readline("lobster> ") {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        editor.add_history_entry(line)?;
        match line {
            ".quit" | ".exit" => return Ok(()),
            ".help" => writeln!(term::out(), "{HELP}")?,
            ".schema" => write!(term::out(), "{}", source.schema()?)?,
            query => source.query(query)?,
        }
    }
}

/// Prints the query with a mark below the problem. The place can come from another computer, so it can
/// be wrong.
pub fn print_error(
    query: &str,
    place: Option<Range<usize>>,
    error: &impl std::fmt::Display,
) -> io::Result<()> {
    let parts = place.and_then(|place| Some((query.get(..place.start)?, query.get(place)?)));
    if let Some((before, part)) = parts {
        let (before, len) = (before.chars().count(), part.chars().count().max(1));
        term::line(format_args!("  {query}"))?;
        term::line(format_args!("  {}{}", " ".repeat(before), "^".repeat(len)))?;
    }
    term::line(format_args!("error: {error}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    #[allow(clippy::reversed_empty_ranges, reason = "a false server can send it")]
    fn a_wrong_place_of_another_computer_is_no_defect() {
        for place in [0..99, 99..100, 1..2, 3..1, usize::MAX..usize::MAX] {
            print_error("ä | x", Some(place), &"no").unwrap();
        }
    }
}
