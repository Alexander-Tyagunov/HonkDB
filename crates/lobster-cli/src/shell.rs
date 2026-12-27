//! The interactive shell, for a file or for a server on this computer or another one.
//!
//! The shell has no rights of its own. A file belongs to the person who can open it, and a server refuses
//! what the token does not permit.

use std::io::{self, Write};
use std::ops::Range;

use anyhow::{Context, Result, bail, ensure};
use lobster_core::{Error, QueryOptions, Zone, is_for_all};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use serde_json::{Value as Json, json};

#[cfg(unix)]
use crate::remote::commands;
use crate::switch::Next;
use crate::target::Target;
use crate::values::Form;
use crate::{describe, field, new_fields, owner, table, term};

pub const MAX_ROWS: usize = 100;
const HELP: &str = "\
Write a query in LobsterQuery, for example:  orders | where total > 100 | sort -total | take 10
Stages: where  select  sort  take  skip  group ... | agg ...
Write a change, and it is saved at once:
  insert orders { customer: 7, total: 12.50 }
  update orders where id = 7 set status = \"paid\"
  delete orders where id = 7
Make and change collections, with the fields as .schema shows them:
  .create tasks title: string, required, due: date, customer: link customers
  .add tasks done: bool, note: string
  .rename tasks.note text
  .rename tasks jobs
Go to another database, which closes this one:
  .open shop.lobster     .open ssh://HOST     .open http://127.0.0.1:7600
  .new shop.lobster      makes the file first
.undo N  take back the change N  .schema  show the collections
.help    show this text          .quit    leave";

/// Runs until the person leaves, or goes to another database. `name` is the name of the database for its questions.
pub fn run(target: &mut Target, name: &str, prompt: &str) -> Result<Option<Next>> {
    let zone = target.zone()?;
    term::line(format_args!("LobsterDB shell for {name}. Write .help for help."))?;
    let mut editor = DefaultEditor::new()?;
    loop {
        let line = match editor.readline(prompt) {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        editor.add_history_entry(line)?;
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match word {
            ".quit" | ".exit" => return Ok(None),
            ".help" => writeln!(term::out(), "{HELP}")?,
            ".schema" => write!(term::out(), "{}", schema(target)?)?,
            ".undo" => match rest.parse::<u64>() {
                Ok(change) => save(target, "", &json!({ "op": "undo", "change": change }))?,
                Err(_) => term::line(format_args!("error: write the number, as in .undo 17"))?,
            },
            ".create" => show(create(target, rest))?,
            ".add" => show(add(target, rest))?,
            ".rename" => show(rename(target, rest))?,
            ".open" | ".new" => {
                let next = if word == ".open" { Next::open(rest) } else { new(target, rest) };
                match next {
                    Ok(next) => return Ok(Some(next)),
                    Err(error) => term::line(format_args!("error: {error:#}"))?,
                }
            }
            word if word.starts_with('.') => {
                term::line(format_args!(
                    "error: there is no command {word}. Write .help for help"
                ))?;
            }
            _ if is_action(line) => match agrees(line, name, false) {
                Ok(true) => save(target, line, &json!({ "op": "run", "action": line }))?,
                Ok(false) => term::line(format_args!("nothing was changed"))?,
                Err(error) => term::line(format_args!("error: {error}"))?,
            },
            _ => query(target, line, zone)?,
        }
    }
}

/// Prints why a command changed nothing. When nobody knows if it did, the text says so, and the next
/// request shows if the connection is lost.
fn show(result: Result<()>) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(error) => term::line(format_args!("error: {error:#}")),
    }
}

fn new(target: &Target, text: &str) -> Result<Next> {
    if target.address().is_some() {
        bail!(
            "each server has one database. For a new one there, run lobster new and lobster serve on \
             its computer. For a new file here, leave and use lobster new"
        );
    }
    Next::new(text)
}

fn schema(target: &mut Target) -> Result<String> {
    match target {
        Target::File(db) => Ok(describe::text(&db.read()?, true)?),
        #[cfg(unix)]
        Target::Remote(client) => commands::describe(client),
    }
}

/// Prints the rows, or the error in the query. An error of this function ends the shell.
#[cfg_attr(not(unix), allow(unused_variables, reason = "a file knows its zone"))]
fn query(target: &mut Target, query: &str, zone: Zone) -> Result<()> {
    match target {
        Target::File(db) => {
            let options = QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() };
            match db.query(query, &options) {
                Ok(result) => table::print(&result, &mut term::out())?,
                Err(Error::Input(error)) => print_error(query, error.span.clone(), &error)?,
                Err(error) => term::line(format_args!("error: {error}"))?,
            }
        }
        #[cfg(unix)]
        Target::Remote(client) => match commands::rows(client, query, MAX_ROWS, zone)? {
            Ok(result) => table::print(&result, &mut term::out())?,
            Err(refusal) => print_error(query, refusal.place, &refusal.error)?,
        },
    }
    Ok(())
}

/// `.create tasks title: string, required, due: date`
fn create(target: &mut Target, text: &str) -> Result<()> {
    let (name, fields) = name_and_fields(text, ".create tasks title: string, due: date")?;
    let count = fields.as_array().map_or(0, Vec::len);
    let change = json!({ "op": "create_collection", "collection": name, "fields": fields });
    // A role that did not work can work again with the new name.
    agree_and_send(target, change, "lobster schema apply --yes")?;
    let s = if count == 1 { "" } else { "s" };
    term::line(format_args!("made the collection {name} with {count} field{s}"))?;
    Ok(())
}

/// `.add tasks done: bool`
fn add(target: &mut Target, text: &str) -> Result<()> {
    let (name, fields) = name_and_fields(text, ".add tasks done: bool")?;
    let change = json!({ "op": "add_fields", "collection": name, "fields": fields });
    let answer = agree_and_send(target, change, "lobster field add --roles-can-use")?;
    for field in fields.as_array().into_iter().flatten() {
        let field = field["name"].as_str().unwrap_or_default();
        term::line(format_args!("added the field {field} to {name}"))?;
    }
    field::note_links(&answer, name)
}

/// `.rename tasks jobs` or `.rename tasks.note text`
fn rename(target: &mut Target, text: &str) -> Result<()> {
    let words: Vec<_> = text.split_whitespace().collect();
    let [from, to] = words[..] else {
        bail!(
            "write the old and the new name, as in .rename tasks jobs, or .rename tasks.note text"
        )
    };
    let (change, option) = match from.split_once('.') {
        Some((collection, field)) => {
            let change = json!({
                "op": "rename_field", "collection": collection, "field": field, "to": to,
            });
            (change, "lobster field rename --yes")
        }
        None => {
            let change = json!({ "op": "rename_collection", "collection": from, "to": to });
            (change, "lobster collection rename --yes")
        }
    };
    field::RenameOptions::default().run(target, change, to, option)
}

fn name_and_fields<'t>(text: &'t str, example: &str) -> Result<(&'t str, Json)> {
    let parts = text.split_once(char::is_whitespace);
    let parts = parts.filter(|(name, _)| !name.ends_with([':', ',']));
    let (name, fields) =
        parts.with_context(|| format!("write a name and fields, as in {example}"))?;
    Ok((name, serde_json::to_value(new_fields::read(fields)?)?))
}

/// Tries the change, asks when a role gets something new, and saves it.
fn agree_and_send(target: &mut Target, mut change: Json, option: &str) -> Result<Json> {
    let tried = target.send(&change, true, Form::EXACT)?;
    ensure!(field::agree_to_answer(&tried, false, option)?, "nothing was changed");
    if change["op"] == "add_fields" {
        change["roles_can_use"] = field::has_question(&tried).into();
    }
    target.send(&change, false, Form::EXACT)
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

/// An error of this function ends the shell, because nobody knows then if the change is saved.
fn save(target: &mut Target, text: &str, change: &Json) -> Result<()> {
    match target.save(&json!({ "changes": [change] }), Form::default())? {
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
            if answer["schema_kept"] == true {
                term::line(format_args!("{}", owner::SCHEMA_STAYS))?;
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
