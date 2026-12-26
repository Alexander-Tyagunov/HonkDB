//! Makes characters visible that a person cannot see and that a program can obey.
//!
//! They can move the cursor of a terminal, turn the order of a text around, or hide a message to an
//! agent in a value that looks empty.

use std::fmt::Write;

use lobster_core::is_invisible;

use crate::term;

/// Returns `true` for a character that shows nothing, or that changes how the others look. These are
/// more than a terminal needs, because an agent also reads what a terminal leaves out.
fn is_hidden(c: char) -> bool {
    term::is_hidden(c) || is_invisible(c)
}

/// Writes them as `\u202e` in a JSON text. The value stays equal for a program that reads the JSON.
///
/// JSON has all its own marks in ASCII, so these characters are only inside of its strings.
pub fn json(text: String) -> String {
    // A line break or a tab between the parts of a JSON text is not inside of a string.
    let must_change = |c: char| is_hidden(c) && !"\n\r\t".contains(c);
    if !text.contains(must_change) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 64);
    for c in text.chars() {
        if must_change(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn hidden_characters_are_visible_and_the_value_stays_equal() {
        let text =
            "a\u{202e}b\u{200b}\u{e0041}\u{1b}[31m\u{9b}\u{7f}\u{feff}\u{2028}ü✈\u{fe0f}\n\"";
        let raw = serde_json::json!([text]).to_string();
        let clean = json(raw);
        assert!(clean.contains(r"\u202e") && clean.contains(r"\udb40\udc41"), "{clean}");
        assert!(!clean.contains(is_hidden) && clean.contains("ü✈\u{fe0f}"), "{clean}");
        assert_eq!(serde_json::from_str::<[String; 1]>(&clean).unwrap()[0], text);
    }
}
