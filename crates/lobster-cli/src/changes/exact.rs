//! Finds a part of JSON in its text. There, a number has all its digits. A parser rounds it to a float.
//!
//! The text must be correct JSON, and an object must have each name only once. `names::check` looks at
//! both before. For other text, the result can be a wrong part or nothing, but never a panic.

#![allow(dead_code, reason = "the fuzz target does not use all of it")]

use std::borrow::Cow;
use std::iter::from_fn;

/// The values of a list, in their order. Another value gives nothing.
pub fn values(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = inside(list, b'[');
    from_fn(move || next(&mut rest))
}

/// The names and values of an object, in their order. Another value gives nothing.
pub fn members(object: &[u8]) -> impl Iterator<Item = (Cow<'_, str>, &[u8])> {
    let mut rest = inside(object, b'{');
    from_fn(move || {
        let name = text_of(next(&mut rest)?)?;
        Some((name, next(&mut rest)?))
    })
}

/// The value of one member of an object.
pub fn member<'t>(object: &'t [u8], name: &str) -> Option<&'t [u8]> {
    members(object).find(|(found, _)| found == name).map(|(_, value)| value)
}

/// The string in a JSON string.
pub fn text_of(json: &[u8]) -> Option<Cow<'_, str>> {
    if json.contains(&b'\\') {
        return serde_json::from_slice(json).ok().map(Cow::Owned);
    }
    let text = json.strip_prefix(b"\"")?.strip_suffix(b"\"")?;
    std::str::from_utf8(text).ok().map(Cow::Borrowed)
}

/// The value without the spaces between its parts. Each number and each string stays as it is.
pub fn compact(value: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(value.len());
    let mut rest = value;
    // It copies long parts, because a call for each byte is slow.
    while !rest.is_empty() {
        let is_end = |byte: &u8| *byte == b'"' || byte.is_ascii_whitespace();
        let end = rest.iter().position(is_end).unwrap_or(rest.len());
        let is_string = rest.get(end) == Some(&b'"');
        let end = if is_string { end + string_length(&rest[end..]) } else { end };
        out.extend_from_slice(&rest[..end]);
        rest = rest[end..].trim_ascii_start();
    }
    String::from_utf8(out).ok()
}

/// The text after the first bracket.
fn inside(text: &[u8], open: u8) -> &[u8] {
    text.trim_ascii_start().strip_prefix(&[open]).unwrap_or_default()
}

/// Takes the next name or value. Returns `None` at the closing bracket.
fn next<'t>(rest: &mut &'t [u8]) -> Option<&'t [u8]> {
    let is_between = |byte: &u8| matches!(byte, b',' | b':') || byte.is_ascii_whitespace();
    let start = rest.iter().position(|byte| !is_between(byte))?;
    let text = &rest[start..];
    let (value, after) = text.split_at(length(text));
    *rest = after;
    (!value.is_empty()).then_some(value)
}

/// The number of bytes of the value at the start of the text.
fn length(text: &[u8]) -> usize {
    match text.first() {
        Some(b'"') => string_length(text),
        Some(b'{' | b'[') => {
            let (mut at, mut depth) = (0, 0_usize);
            while let Some(byte) = text.get(at) {
                match byte {
                    b'"' => {
                        at += string_length(&text[at..]);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => depth -= 1,
                    _ => {}
                }
                at += 1;
                if depth == 0 {
                    return at;
                }
            }
            text.len()
        }
        _ => {
            let is_end =
                |byte: &u8| matches!(byte, b',' | b'}' | b']') || byte.is_ascii_whitespace();
            text.iter().position(is_end).unwrap_or(text.len())
        }
    }
}

/// The number of bytes of the string at the start of the text, with both quotes.
fn string_length(text: &[u8]) -> usize {
    let mut at = 1;
    while let Some(byte) = text.get(at) {
        match byte {
            b'\\' => at += 2,
            b'"' => return at + 1,
            _ => at += 1,
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn it_finds_each_part_with_its_text() {
        let text = br#" { "a" : 1.50 ,"b":[ -0, {"x":"]}\"," } ,[] ],
            "\u0063" : "\\", "d":{},"e":null,"f":12345678901234567890123}"#;
        let found: Vec<_> = members(text)
            .map(|(name, value)| (name.into_owned(), std::str::from_utf8(value).unwrap()))
            .collect();
        let wanted = [
            ("a", "1.50"),
            ("b", r#"[ -0, {"x":"]}\"," } ,[] ]"#),
            ("c", r#""\\""#),
            ("d", "{}"),
            ("e", "null"),
            ("f", "12345678901234567890123"),
        ];
        assert_eq!(found, wanted.map(|(name, value)| (name.to_owned(), value)));
        let list = member(text, "b").unwrap();
        assert_eq!(values(list).collect::<Vec<_>>(), [&b"-0"[..], br#"{"x":"]}\"," }"#, b"[]"]);
        assert_eq!(compact(list).unwrap(), r#"[-0,{"x":"]}\","},[]]"#);
        assert_eq!(compact(br#" "a  \" b" "#).unwrap(), r#""a  \" b""#);
        assert_eq!(member(text, "g"), None);
        assert_eq!((values(text).count(), members(list).count()), (0, 0));
        assert_eq!((values(b" [ ] ").count(), members(b"{}").count()), (0, 0));
    }

    #[test]
    fn a_part_of_a_text_is_no_panic() {
        let text = r#"{"a":[1,{"b":"\u00e9\\"}],"c":"é"}"#.as_bytes();
        for start in 0..text.len() {
            for end in start..=text.len() {
                let part = &text[start..end];
                members(part).count();
                values(part).count();
                compact(part);
                text_of(part);
            }
        }
    }
}
