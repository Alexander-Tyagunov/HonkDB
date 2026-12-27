//! The interactive shell, for a file or a server on another computer.

use std::io::{self, Write};
use std::ops::Range;

use anyhow::Result;
use lobster_core::{Database, Error, QueryOptions, is_for_all};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use serde_json::{Value as Json, json};

use crate::target::{self, Answered};
use crate::values::Form;
use crate::{describe, field, table, term};

pub const MAX_ROWS: usize = 100;
const HELP: &str = "\
Write a query in LobsterQuery, for example:  orders | where total > 100 | sort -total | take 10
Stages: where  select  sort  take  skip  group ... | agg ...
Write a change, and it is saved at once:
  insert orders { customer: 7, total: 12.50 }
  update orders where id = 7 set status = \"paid\"
  delete orders where id = 7
.undo N  take back the change N  .schema  show the collections
.help    show this text          .quit    leave";

/// Where the data come from.
pub trait Source {
    fn schema(&mut self) -> Result<String>;

    /// Prints the rows, or the error in the query. An error of this function ends the shell.
    fn query(&mut self, query: &str) -> Result<()>;

    /// Saves the body of a `/v1/write`. An error of this function ends the shell, because nobody knows
    /// then if the change is saved.
    fn save(&mut self, body: &Json) -> Result<Answered>;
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

    fn save(&mut self, body: &Json) -> Result<Answered> {
        target::save_here(self, body, Form::default())
    }
}

/// Runs until the person leaves. `name` is the name of the database for its questions.
pub fn run(source: &mut impl Source, name: &str, prompt: &str) -> Result<()> {
    term::line(format_args!("LobsterDB shell. Write .help for help."))?;
    let mut editor = DefaultEditor::new()?;
    loop {
        let line = match editor.readline(prompt) {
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
            line if line.split_whitespace().next() == Some(".undo") => {
                match line[".undo".len()..].trim().parse::<u64>() {
                    Ok(change) => save(source, "", &json!({ "op": "undo", "change": change }))?,
                    Err(_) => term::line(format_args!("error: write the number, as in .undo 17"))?,
                }
            }
            line if is_action(line) => match agrees(line, name, false) {
                Ok(true) => save(source, line, &json!({ "op": "run", "action": line }))?,
                Ok(false) => term::line(format_args!("nothing was changed"))?,
                Err(error) => term::line(format_args!("error: {error}"))?,
            },
            query => source.query(query)?,
        }
    }
}

/// Returns `true` for `insert`, `update` or `delete` with the name of a collection after it. A
/// collection can have one of these names too, and then a query has a `|` or nothing there.
fn is_action(line: &str) -> bool {
    let Some((word, rest)) = line.split_once(char::is_whitespace) else { return false };
    ["insert", "update", "delete"].contains(&word) && !rest.trim_start().starts_with('|')
}

/// Asks before a change of all records of a collection. An action with an error needs no question,
/// because the database refuses it.
pub fn agrees(action: &str, name: &str, has_yes: bool) -> Result<bool> {
    if has_yes || !is_for_all(action).unwrap_or(false) {
        return Ok(true);
    }
    let text = format!("This is for all records of a collection in {name}.");
    field::ask(&text, "Continue?", "lobster write --yes")
}

fn save(source: &mut impl Source, text: &str, change: &Json) -> Result<()> {
    match source.save(&json!({ "changes": [change] }))? {
        Ok(answer) => {
            let answer: Json = serde_json::from_str(&answer)?;
            let done = match answer["ran"][0]["writes"].as_u64() {
                Some(1) => "1 record changed".to_owned(),
                Some(writes) => format!("{writes} records changed"),
                None => "done".to_owned(),
            };
            match answer["change"].as_u64() {
                Some(change) => {
                    term::line(format_args!("{done}. To take it back, write: .undo {change}"))?;
                }
                None => term::line(format_args!("{done}"))?,
            }
        }
        Err(refusal) => print_error(text, refusal.place, &refusal.error)?,
    }
    Ok(())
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
    fn a_query_of_a_collection_with_the_name_of_an_action_is_a_query() {
        for action in ["insert a { b: 1 }", "update a where true set b = 1", "delete  a where x"] {
            assert!(is_action(action), "{action}");
        }
        for query in
            ["update", "delete | take 3", "insert  | sort id", "updates | take 1", "orders"]
        {
            assert!(!is_action(query), "{query}");
        }
    }

    #[test]
    #[allow(clippy::reversed_empty_ranges, reason = "a false server can send it")]
    fn a_wrong_place_of_another_computer_is_no_defect() {
        for place in [0..99, 99..100, 1..2, 3..1, usize::MAX..usize::MAX] {
            print_error("ä | x", Some(place), &"no").unwrap();
        }
    }
}
