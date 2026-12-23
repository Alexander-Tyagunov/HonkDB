//! Export of a collection as JSON lines.

use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use lobster_core::{Database, QueryOptions, Value, write_json_text};

const BATCH: usize = 10_000;

/// Writes all records in id order. One snapshot gives a consistent file.
pub fn run(db: &Database, collection: &str, output: Option<&Path>) -> Result<()> {
    let snapshot = db.read()?;
    // This check also keeps other query text out of the collection name.
    snapshot.catalog().collection(collection)?;
    let mut out: Box<dyn Write> = match output {
        Some(path) => {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            // Other users of the computer must not read the data.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = options.open(path);
            Box::new(file.with_context(|| format!("cannot create {}", path.display()))?)
        }
        None => Box::new(io::stdout()),
    };
    let mut out = BufWriter::new(&mut out);
    let mut last = 0;
    loop {
        let query = format!("{collection} | where id > {last} | sort id | take {BATCH}");
        let result = snapshot.query(&query, &QueryOptions::default())?;
        let mut line = String::new();
        for row in &result.rows {
            line.clear();
            for (column, value) in result.columns.iter().zip(row) {
                line.push(if line.is_empty() { '{' } else { ',' });
                write_json_text(&column.name, &mut line);
                line.push(':');
                value.write_json(&mut line);
            }
            line.push_str("}\n");
            out.write_all(line.as_bytes())?;
        }
        match result.rows.last().map(|row| &row[0]) {
            Some(Value::Int(id)) if result.rows.len() == BATCH => last = *id,
            _ => break,
        }
    }
    out.flush()?;
    Ok(())
}
