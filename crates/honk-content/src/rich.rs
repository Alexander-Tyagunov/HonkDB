//! Text with a format, as data and not as HTML.
//!
//! The value is a list of parts. A text is a list of pieces, and a piece is a text or an object with
//! marks and a link:
//!
//! ```json
//! [{"type": "p", "text": ["Read ", {"text": "the guide", "marks": ["strong"], "url": "/guide"}]},
//!  {"type": "ul", "items": [["One"], ["Two"]]}]
//! ```

use honk_core::{InputError, cut};
use serde_json::{Map, Value as Json};

use crate::atoms::{self, escape};
use crate::definition::{Kind, Setting, wrong};
use crate::values::{DOCUMENT_HINT, Look, add_words, check_text};

/// The most parts, and the most pieces of all parts together.
const MAX_PIECES: usize = 5000;
/// The types with a text, and their tags.
const TEXTS: [(&str, &str); 6] = [
    ("p", "p"),
    ("h2", "h2"),
    ("h3", "h3"),
    ("h4", "h4"),
    ("quote", "blockquote"),
    ("code", "pre"),
];
const LISTS: [&str; 2] = ["ul", "ol"];
const MARKS: [&str; 6] = ["strong", "em", "code", "s", "sub", "sup"];

/// Checks a value and returns its short form.
pub(crate) fn check(
    value: &Json,
    setting: &Setting,
    look: &mut Look<'_>,
) -> Result<Json, InputError> {
    let Some(parts) = value.as_array() else {
        let hint = r#"write it as [{"type": "p", "text": ["Hello"]}]"#;
        return Err(wrong("a rich text is a list of parts").hint(hint));
    };
    let mut count = 0;
    let mut out = Vec::with_capacity(parts.len().min(MAX_PIECES));
    for (i, part) in parts.iter().enumerate() {
        let part = check_part(part, setting, look, &mut count);
        out.push(part.map_err(|error| error.context(format_args!("part {}", i + 1)))?);
    }
    Ok(Json::Array(out))
}

fn check_part(
    part: &Json,
    setting: &Setting,
    look: &mut Look<'_>,
    count: &mut usize,
) -> Result<Json, InputError> {
    let types = || TEXTS.iter().map(|(name, _)| *name).chain(LISTS);
    let part = part.as_object().ok_or_else(|| wrong("a part must be an object with a type"))?;
    let kind = part.get("type").and_then(Json::as_str).unwrap_or_default();
    let field = if LISTS.contains(&kind) { "items" } else { "text" };
    if !types().any(|name| name == kind) {
        return Err(InputError::unknown("type of a part", kind, types()));
    }
    if let Some(name) = part.keys().find(|name| *name != "type" && *name != field) {
        return Err(InputError::unknown("field", name, ["type", field]));
    }
    let Some(content) = part.get(field).and_then(Json::as_array) else {
        return Err(wrong(format!("the part {kind} needs '{field}', a list")));
    };
    let content = if field == "text" {
        check_pieces(content, setting, look, count)?
    } else {
        let mut items = Vec::with_capacity(content.len().min(MAX_PIECES));
        for item in content {
            let item = item.as_array().ok_or_else(|| {
                wrong("each item is a list of pieces").hint(r#"write it as [["One"], ["Two"]]"#)
            })?;
            add(count)?;
            items.push(check_pieces(item, setting, look, count)?);
        }
        Json::Array(items)
    };
    add(count)?;
    let mut out = Map::new();
    out.insert("type".into(), kind.into());
    out.insert(field.into(), content);
    Ok(Json::Object(out))
}

fn add(count: &mut usize) -> Result<(), InputError> {
    *count += 1;
    if *count > MAX_PIECES {
        return Err(wrong(format!("a rich text has at most {MAX_PIECES} pieces")));
    }
    Ok(())
}

fn check_pieces(
    pieces: &[Json],
    setting: &Setting,
    look: &mut Look<'_>,
    count: &mut usize,
) -> Result<Json, InputError> {
    let mut out = Vec::with_capacity(pieces.len().min(MAX_PIECES));
    for piece in pieces {
        add(count)?;
        out.push(check_piece(piece, setting, look)?);
    }
    Ok(Json::Array(out))
}

fn check_piece(piece: &Json, setting: &Setting, look: &mut Look<'_>) -> Result<Json, InputError> {
    if let Some(text) = piece.as_str() {
        check_text(text)?;
        return Ok(piece.clone());
    }
    const FIELDS: [&str; 4] = ["text", "marks", "url", "document"];
    let piece = piece.as_object().ok_or_else(|| wrong("a piece is a text or an object"))?;
    if let Some(name) = piece.keys().find(|name| !FIELDS.contains(&name.as_str())) {
        return Err(InputError::unknown("field of a piece", name, FIELDS));
    }
    let Some(text) = piece.get("text").and_then(Json::as_str) else {
        return Err(wrong("a piece needs 'text'"));
    };
    check_text(text)?;
    let mut out = Map::new();
    out.insert("text".into(), text.into());
    if let Some(marks) = piece.get("marks") {
        let marks = marks.as_array().ok_or_else(|| wrong("marks is a list"))?;
        // The order of MARKS is the order of the tags, and each mark is there one time.
        for mark in marks {
            let mark = mark.as_str().unwrap_or_default();
            if !MARKS.contains(&mark) {
                return Err(InputError::unknown("mark", mark, MARKS));
            }
        }
        let kept = MARKS.iter().filter(|name| marks.iter().any(|mark| mark == **name));
        let kept: Vec<Json> = kept.map(|name| Json::from(*name)).collect();
        if !kept.is_empty() {
            out.insert("marks".into(), kept.into());
        }
    }
    match (piece.get("url"), piece.get("document")) {
        (Some(_), Some(_)) => return Err(wrong("a piece has a url or a document, and not both")),
        (Some(url), None) => {
            let Some(url) = url.as_str().and_then(atoms::url) else {
                let error = format!("{} is not a valid address", cut(&url.to_string()));
                return Err(
                    wrong(error).hint("use https://, mailto:, tel:, or a path such as /about")
                );
            };
            out.insert("url".into(), url.into());
        }
        (None, Some(id)) => {
            let id = id.as_u64().filter(|id| *id > 0);
            let id = id.ok_or_else(|| wrong("document is no document").hint(DOCUMENT_HINT))?;
            // A link can go to each type of document.
            let any = Setting { kind: Kind::Document, accepts: Vec::new(), ..setting.clone() };
            look(&any, id)?;
            out.insert("document".into(), id.into());
        }
        (None, None) => {}
    }
    Ok(Json::Object(out))
}

/// Calls `visit` for each piece. A value of an earlier definition can have another form, so a wrong
/// part has no pieces.
fn pieces<'a>(value: &'a Json, visit: &mut dyn FnMut(&'a Json)) {
    for part in value.as_array().into_iter().flatten() {
        for piece in part.get("text").and_then(Json::as_array).into_iter().flatten() {
            visit(piece);
        }
        for item in part.get("items").and_then(Json::as_array).into_iter().flatten() {
            item.as_array().into_iter().flatten().for_each(&mut *visit);
        }
    }
}

fn text_of(piece: &Json) -> &str {
    piece.as_str().or_else(|| piece.get("text")?.as_str()).unwrap_or_default()
}

pub(crate) fn words(value: &Json, out: &mut String) {
    for part in value.as_array().into_iter().flatten() {
        let mut text = String::new();
        pieces(&Json::Array(vec![part.clone()]), &mut |piece| text.push_str(text_of(piece)));
        add_words(&text, out);
    }
}

pub(crate) fn links(value: &Json, visit: &mut dyn FnMut(u64)) {
    pieces(value, &mut |piece| {
        if let Some(id) = piece.get("document").and_then(Json::as_u64) {
            visit(id);
        }
    });
}

/// The places of the documents in a value that nobody checked yet.
pub(crate) fn change_links(value: &mut Json, visit: &mut dyn FnMut(&mut Json)) {
    let mut change = |pieces: &mut Json| {
        for piece in pieces.as_array_mut().into_iter().flatten() {
            piece.get_mut("document").into_iter().for_each(&mut *visit);
        }
    };
    for part in value.as_array_mut().into_iter().flatten() {
        part.get_mut("text").into_iter().for_each(&mut change);
        let items = part.get_mut("items").and_then(Json::as_array_mut);
        items.into_iter().flatten().for_each(&mut change);
    }
}

/// Writes a checked value as HTML. `address` gives the address of a document.
pub(crate) fn render(value: &Json, address: &dyn Fn(u64) -> Option<String>, out: &mut String) {
    for part in value.as_array().into_iter().flatten() {
        let kind = part.get("type").and_then(Json::as_str).unwrap_or_default();
        if let Some((_, tag)) = TEXTS.iter().find(|(name, _)| *name == kind) {
            let (open, close) = if *tag == "pre" { ("<code>", "</code>") } else { ("", "") };
            *out += &format!("<{tag}>{open}");
            render_pieces(part.get("text"), address, out);
            *out += &format!("{close}</{tag}>");
        } else if let Some(tag) = LISTS.iter().find(|name| **name == kind) {
            *out += &format!("<{tag}>");
            for item in part.get("items").and_then(Json::as_array).into_iter().flatten() {
                out.push_str("<li>");
                render_pieces(Some(item), address, out);
                out.push_str("</li>");
            }
            *out += &format!("</{tag}>");
        }
    }
}

fn render_pieces(pieces: Option<&Json>, address: &dyn Fn(u64) -> Option<String>, out: &mut String) {
    for piece in pieces.and_then(Json::as_array).into_iter().flatten() {
        let url = piece.get("url").and_then(Json::as_str).and_then(atoms::url);
        let url = url.or_else(|| address(piece.get("document")?.as_u64()?));
        if let Some(url) = &url {
            out.push_str("<a href=\"");
            escape(url, out);
            out.push_str("\">");
        }
        let marks = piece.get("marks").and_then(Json::as_array);
        let has = |name: &str| marks.is_some_and(|marks| marks.iter().any(|mark| mark == name));
        let marks: Vec<&str> = MARKS.into_iter().filter(|name| has(name)).collect();
        for mark in &marks {
            *out += &format!("<{mark}>");
        }
        escape(text_of(piece), out);
        for mark in marks.iter().rev() {
            *out += &format!("</{mark}>");
        }
        if url.is_some() {
            out.push_str("</a>");
        }
    }
}
