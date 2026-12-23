//! The interactive shell.

use std::io;

use anyhow::Result;
use lobster_core::{Database, Error, InputError, QueryOptions};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

use crate::{describe, table};

const MAX_ROWS: usize = 100;
const HELP: &str = "\
Write a query, for example:  orders | where total > 100 | sort -total | take 10
Stages: where  select  sort  take  skip  group ... | agg ...
.schema  show the collections    .help  show this text    .quit  leave";

pub fn run(db: &Database) -> Result<()> {
    println!("LobsterDB shell. Write .help for help.");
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
            ".help" => println!("{HELP}"),
            ".schema" => print!("{}", describe::text(&db.read()?)?),
            query => match db
                .query(query, &QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() })
            {
                Ok(result) => table::print(&result, &mut io::stdout().lock())?,
                Err(Error::Input(error)) => print_error(query, &error),
                Err(error) => println!("error: {error}"),
            },
        }
    }
}

/// Prints the query with a mark below the problem.
fn print_error(query: &str, error: &InputError) {
    if let Some(span) = &error.span {
        let before = query[..span.start].chars().count();
        let len = query[span.clone()].chars().count().max(1);
        println!("  {query}\n  {}{}", " ".repeat(before), "^".repeat(len));
    }
    println!("error: {error}");
}
