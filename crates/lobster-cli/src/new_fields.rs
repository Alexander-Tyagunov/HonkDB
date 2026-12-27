//! The fields in a line of the shell, such as `title: string, required, due: date = today()`.
//!
//! This is the form in which `.schema` shows a field, so there is nothing else to learn. The types and
//! all checks are the ones of `/v1/write`.

use anyhow::{Context, Result, bail, ensure};
use lobster_core::{Field, Type};
use serde_json::Value as Json;

/// Reads fields with commas between them. `indexed`, `unique` and `required` belong to the field before.
pub fn read(text: &str) -> Result<Vec<Field>> {
    let mut fields: Vec<Field> = Vec::new();
    for part in split(text, ',')? {
        let part = part.trim();
        let [name, rest @ ..] = &split(part, ':')?[..] else { continue };
        if rest.is_empty() {
            let field = fields.last_mut();
            match (part, field) {
                ("indexed", Some(field)) => field.indexed = true,
                ("unique", Some(field)) => field.unique = true,
                ("required", Some(field)) => field.required = true,
                _ => bail!(
                    "write each field as NAME: TYPE, and after it indexed, unique or required, but not \
                     '{part}'. For example: title: string, required, due: date"
                ),
            }
            continue;
        }
        fields.push(field(name.trim(), part[name.len() + 1..].trim())?);
    }
    Ok(fields)
}

fn field(name: &str, text: &str) -> Result<Field> {
    let parts = split(text, '=')?;
    let ty = parts.first().map_or("", |ty| ty.trim());
    let mut field = Field::new(name, ty.parse::<Type>()?);
    if parts.len() > 1 {
        let default = text.split_once('=').map_or("", |(_, default)| default).trim();
        ensure!(!default.is_empty(), "the field '{name}' has no value after =");
        let is_text = matches!(field.ty, Type::Choice(_))
            || matches!(field.ty, Type::Date | Type::Timestamp) && default.ends_with(')');
        match serde_json::from_str::<Json>(default) {
            Ok(value) => field.default = Some(value),
            Err(_) if is_text => field.default = Some(default.into()),
            Err(_) => field.default_expression = Some(default.into()),
        }
    }
    Ok(field)
}

/// Splits at a sign that is not in quotes and not in brackets.
fn split(text: &str, at: char) -> Result<Vec<&str>> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0_usize);
    let (mut is_quoted, mut is_escaped) = (false, false);
    for (i, c) in text.char_indices() {
        if is_quoted {
            is_quoted = is_escaped || c != '"';
            is_escaped = c == '\\' && !is_escaped;
            continue;
        }
        match c {
            '"' => is_quoted = true,
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.checked_sub(1).context("a bracket has no start")?,
            c if c == at && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    ensure!(!is_quoted && depth == 0, "a quote or a bracket has no end");
    parts.push(&text[start..]);
    Ok(parts)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// A person can copy a line of `.schema`.
    #[test]
    fn the_form_of_the_schema_comes_back() {
        for text in [
            "title: string",
            "email: string, unique, required",
            "status: choice [new, paid, \"a, b: c\"] = new, indexed",
            "customer: link customers, required",
            "total: money EUR = \"0.00\"",
            "joined: date = today()",
            "due: date = issued + 14",
            "note: string = \"a \\\" = [, b: c\"",
            "count: int = 0, required",
        ] {
            let fields = read(text).unwrap();
            assert_eq!(fields.len(), 1, "{text}");
            assert_eq!(fields[0].to_string(), text);
        }
        let all = read("a: string, required, b:int,indexed , c: choice [x, y]").unwrap();
        let all: Vec<_> = all.iter().map(ToString::to_string).collect();
        assert_eq!(all, ["a: string, required", "b: int, indexed", "c: choice [x, y]"]);
    }

    #[test]
    fn a_wrong_text_is_an_error_and_no_defect() {
        for wrong in [
            "",
            ",",
            "a",
            "required",
            "a:",
            "a: strin",
            "a: string,",
            "a: string required",
            "a: string, need",
            "a: choice [x",
            "a: string = \"x",
            "a: string]",
            "a: string =",
            "a: string = \"\\\"",
            "ä: ü, ö",
            ": string: x",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }
}
