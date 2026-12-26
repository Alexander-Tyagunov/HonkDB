//! Prints a result as a text table.

use std::io::{self, Write};

use lobster_core::{QueryResult, Type, Value};

use crate::term::{is_hidden, one_line};

const MAX_WIDTH: usize = 40;

pub fn print(result: &QueryResult, out: &mut impl Write) -> io::Result<()> {
    let header = result.columns.iter().map(|c| one_line(&c.name)).collect();
    let cells = |row: &Vec<Value<'static>>| {
        let cells = row.iter().zip(&result.columns);
        cells.map(|(value, column)| shorten(&value.show(&column.ty))).collect()
    };
    let rows = result.rows.iter().map(cells);
    let lines: Vec<Vec<String>> = std::iter::once(header).chain(rows).collect();
    let widths: Vec<usize> = (0..result.columns.len())
        .map(|i| lines.iter().map(|line| line[i].chars().count()).max().unwrap_or(0))
        .collect();
    for (n, line) in lines.iter().enumerate() {
        let mut text = String::new();
        for ((cell, &width), column) in line.iter().zip(&widths).zip(&result.columns) {
            let number = matches!(
                column.ty,
                Type::Int | Type::Float | Type::Decimal | Type::Money(_) | Type::Link(_)
            );
            let cell =
                if number { format!("{cell:>width$}  ") } else { format!("{cell:<width$}  ") };
            text.push_str(&cell);
        }
        writeln!(out, "{}", text.trim_end())?;
        if n == 0 {
            let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
            writeln!(out, "{}", rule.join("  "))?;
        }
    }
    let stats = &result.stats;
    let more = if stats.truncated { " (more exist, use take)" } else { "" };
    if stats.is_hidden {
        return writeln!(out, "{} rows{more}", result.rows.len());
    }
    writeln!(
        out,
        "{} rows{more}, {} scanned, {:.3} ms, {}",
        result.rows.len(),
        stats.scanned,
        stats.elapsed.as_secs_f64() * 1000.0,
        one_line(&stats.plan)
    )
}

/// Keeps control characters and long text from breaking the table.
fn shorten(text: &str) -> String {
    let clean = |c: char| if is_hidden(c) { ' ' } else { c };
    if text.chars().count() <= MAX_WIDTH {
        return text.chars().map(clean).collect();
    }
    text.chars().take(MAX_WIDTH - 1).map(clean).chain(['…']).collect()
}
