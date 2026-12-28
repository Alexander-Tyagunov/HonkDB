//! The answer to a query, in few tokens.
//!
//! An agent pays for each token, and some clients put an answer of more than 50,000 characters in a
//! file that the agent cannot read. So an answer has a small limit, and says how to get the rest.

use honk_core::{Column, QueryResult, Value, write_json_text};
use serde_json::Value as Json;

use super::cite::Cite;
use crate::visible;

/// The most bytes in one answer.
pub const MAX_ANSWER: usize = 40_000;
/// The most characters of one text, when the answer has more than one row.
const MAX_TEXT: usize = 1_000;
/// A place for the last members of the answer.
const RESERVE: usize = 2_000;
/// Below this number, another query would not be much faster.
const MANY: u64 = 10_000;
/// The answer names at most this many texts that it cut.
const MAX_CUT: usize = 20;

struct Writer {
    out: String,
    /// The row, the column and the number of characters of each text that is not complete.
    cut: Vec<String>,
    from: usize,
    max_text: usize,
}

/// Writes the rows that fit. Returns an error when not even one row fits. `from` is the number of
/// characters to leave out at the start of a text. Only a client that asks for citations gets `cite`.
pub fn text(
    result: &QueryResult,
    from: usize,
    cite: Option<&Cite>,
) -> Result<String, &'static str> {
    let count = result.rows.len();
    if from > 0 && count != 1 {
        return Err("text_from needs a query with one row: use where id = N");
    }
    // Some characters need six bytes, so a shorter part can fit when a long one does not.
    let sizes: &[usize] =
        if count == 1 { &[MAX_ANSWER / 2, MAX_ANSWER / 8, MAX_TEXT] } else { &[MAX_TEXT] };
    let mut best = None;
    for &max_text in sizes {
        let (writer, shown) = rows(result, from, max_text);
        if writer.out.len() > MAX_ANSWER - RESERVE {
            return Err(
                "the names of the columns are too long for one answer: select fewer fields",
            );
        }
        if shown > 0 || count == 0 {
            best = Some((writer, shown));
            break;
        }
    }
    let (writer, shown) = best.ok_or("one row is too large for one answer: select fewer fields")?;
    let mut out = writer.out;
    out.push_str(&format!("],\"count\":{shown}"));
    if shown < count || result.stats.truncated {
        out.push_str(&format!(
            ",\"more\":true,\"next\":\"for the next rows, add at the end of the query: | skip {shown}\""
        ));
    }
    if !writer.cut.is_empty() {
        let list = writer.cut.iter().take(MAX_CUT).cloned().collect::<Vec<_>>().join(",");
        out.push_str(&format!(
            ",\"cut\":[{list}],\"cut_count\":{},\"cut_help\":\"these texts are not complete: \
             select one field of one record with where id = N, and use text_from for the next part\"",
            writer.cut.len()
        ));
    }
    if result.stats.scanned >= MANY && !result.stats.is_hidden {
        out.push_str(&format!(",\"scanned\":{},\"plan\":", result.stats.scanned));
        let plan: String = result.stats.plan.chars().take(200).collect();
        write_json_text(&plan, &mut out);
    }
    if let Some(cite) = cite {
        // The rows matter more. Hidden characters get longer at the end.
        let room = MAX_ANSWER.saturating_sub(visible::json(out.clone()).len() + 1);
        out.push_str(&cite.members(result, shown, room));
    }
    out.push('}');
    Ok(visible::json(out))
}

/// Writes the names of the columns, and the rows until the answer is full.
fn rows(result: &QueryResult, from: usize, max_text: usize) -> (Writer, usize) {
    let mut writer = Writer { out: String::new(), cut: Vec::new(), from, max_text };
    writer.head(&result.columns);
    let mut shown = 0;
    for row in &result.rows {
        let (length, cut) = (writer.out.len(), writer.cut.len());
        writer.row(row, shown, &result.columns);
        if writer.out.len() > MAX_ANSWER - RESERVE {
            writer.out.truncate(length);
            writer.cut.truncate(cut);
            break;
        }
        shown += 1;
    }
    (writer, shown)
}

impl Writer {
    fn head(&mut self, columns: &[Column]) {
        self.out.push_str("{\"columns\":[");
        for (i, column) in columns.iter().enumerate() {
            self.comma(i);
            write_json_text(&column.name, &mut self.out);
        }
        self.out.push_str("],\"types\":[");
        for (i, column) in columns.iter().enumerate() {
            self.comma(i);
            write_json_text(&column.ty.short_name(), &mut self.out);
        }
        self.out.push_str("],\"rows\":[");
    }

    fn comma(&mut self, i: usize) {
        if i > 0 {
            self.out.push(',');
        }
    }

    fn row(&mut self, row: &[Value<'_>], number: usize, columns: &[Column]) {
        self.comma(number);
        self.out.push('[');
        for (i, value) in row.iter().enumerate() {
            self.comma(i);
            match value {
                Value::Str(text) | Value::Json(text) if self.from > 0 || self.is_long(text) => {
                    let mut chars = text.chars();
                    let part: String = chars.by_ref().skip(self.from).take(self.max_text).collect();
                    // The part of a JSON value is not JSON, so it is a text.
                    self.add(&part);
                    if chars.next().is_some() {
                        let mut cut = format!("{{\"row\":{number},\"column\":");
                        write_json_text(&columns[i].name, &mut cut);
                        let next = self.from + self.max_text;
                        let all = text.chars().count();
                        cut.push_str(&format!(",\"characters\":{all},\"next_text_from\":{next}}}"));
                        self.cut.push(cut);
                    }
                }
                other => {
                    let mut text = String::new();
                    other.write_exact_json(&columns[i].ty, &mut text);
                    self.out.push_str(&visible::json(text));
                }
            }
            // The rest of a row that does not fit only costs time.
            if self.out.len() > MAX_ANSWER {
                break;
            }
        }
        self.out.push(']');
    }

    fn add(&mut self, text: &str) {
        let mut json = String::new();
        write_json_text(text, &mut json);
        self.out.push_str(&visible::json(json));
    }

    fn is_long(&self, text: &str) -> bool {
        text.len() > self.max_text && text.chars().nth(self.max_text).is_some()
    }
}

/// Cuts a text for people and agents, such as an error, which can repeat a long question.
pub fn short(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{} ... (cut)", &text[..end]),
        None => text.to_owned(),
    }
}

/// Cuts lines that do not fit, and says so.
pub fn within(text: String, rest: &str) -> String {
    if text.len() <= MAX_ANSWER {
        return text;
    }
    let end = text.floor_char_boundary(MAX_ANSWER - RESERVE);
    let end = text[..end].rfind('\n').unwrap_or(end);
    format!("{}\n... {rest}\n", &text[..end])
}

/// The answer to a write. What is saved is saved, so a long answer gets shorter and is no error.
pub fn saved(text: String) -> String {
    let text = visible::json(text);
    if text.len() <= MAX_ANSWER {
        return text;
    }
    let Ok(Json::Object(answer)) = serde_json::from_str(&text) else { return text };
    for most in [100, 10] {
        let mut short = Json::Object(answer.clone());
        shorten(&mut short, most);
        short["cut_help"] = format!("a list shows at most {most} items").into();
        let short = visible::json(short.to_string());
        if short.len() <= MAX_ANSWER {
            return short;
        }
    }
    let kept = ["committed", "dry_run", "change", "content"];
    let mut answer = answer;
    answer.retain(|name, _| kept.contains(&&**name));
    // A publish needs the sha256 of its dry run, however many pages it has.
    for done in answer.get_mut("content").and_then(Json::as_array_mut).into_iter().flatten() {
        if let Some(members) = done.as_object_mut() {
            members.retain(|_, value| !value.is_array() && !value.is_object());
        }
    }
    if answer.get("content").is_some_and(|done| done.to_string().len() > MAX_ANSWER / 2) {
        answer.remove("content");
    }
    answer.insert("cut_help".into(), "the rest was too long for one answer".into());
    Json::Object(answer).to_string()
}

fn shorten(value: &mut Json, most: usize) {
    match value {
        Json::Array(list) => {
            list.truncate(most);
            list.iter_mut().for_each(|item| shorten(item, most));
        }
        Json::Object(members) => members.values_mut().for_each(|item| shorten(item, most)),
        Json::String(text) => *text = short(text, MAX_TEXT),
        _ => {}
    }
}
