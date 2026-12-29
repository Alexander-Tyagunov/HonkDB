//! Texts from other people and programs, without a character that hides something.

use std::fmt::Write;

use honk_core::is_invisible;

/// Whether nobody can see this character.
pub fn is_hidden(c: char) -> bool {
    is_invisible(c) || (c.is_control() && !"\n\t".contains(c))
}

/// The text of another person or program, with codes for the characters that nobody can see.
pub fn plain(text: &str) -> String {
    with_codes(text).unwrap_or_else(|| text.to_owned())
}

/// The same for one line. No part of the text is missing.
pub fn plain_line(text: &str) -> String {
    plain(text).replace(['\n', '\t'], " ")
}

/// The text with codes for the characters that nobody can see. `None` when there are none.
pub fn with_codes(text: &str) -> Option<String> {
    if !text.contains(is_hidden) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    for c in text.chars() {
        if is_hidden(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Text from another computer. It has no meaning here, and what nobody can see gets a code.
pub fn shown(text: &str) -> String {
    plain(text)
}

/// The same with a capital letter and a full stop.
pub fn sentence(text: &str) -> String {
    let mut chars = shown(text).chars().collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    let text: String = chars.into_iter().collect();
    if text.ends_with(['.', '!', '?']) { text } else { format!("{text}.") }
}
