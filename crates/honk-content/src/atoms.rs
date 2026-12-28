//! Small values with their own rules: addresses, colors, lengths and dates.
//!
//! Each function returns the text that a page gets. It is made from what the parser understood, so a
//! page never has a part that the parser did not see.

use std::fmt::Write as _;

use honk_core::is_invisible;

const MAX_URL: usize = 2000;
/// The largest number of a length.
const MAX_LENGTH: f64 = 100_000.0;
const UNITS: [&str; 10] = ["px", "rem", "em", "%", "vw", "vh", "ch", "fr", "deg", "ms"];

/// Reads an address for a link: `https`, `http`, `mailto`, `tel`, a path of this site or a place in the
/// page.
///
/// A browser removes tabs and line ends from an address and reads `\` as `/`, so `/\t/a.b` goes to
/// another site. An address with one of these characters is refused, and then the browser sees the
/// same start as this function.
pub fn url(text: &str) -> Option<String> {
    let is_bad = |c: char| c.is_control() || c.is_whitespace() || is_invisible(c) || c == '\\';
    if text.is_empty() || text.len() > MAX_URL || text.chars().any(is_bad) {
        return None;
    }
    if text.starts_with('#') || (text.starts_with('/') && !text.starts_with("//")) {
        return Some(text.to_owned());
    }
    let (scheme, rest) = text.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "https" | "http" => {
            let rest = rest.strip_prefix("//")?;
            let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
            // A user before the @ makes a link look like it goes to another site.
            let is_good = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']');
            let has_name = host.starts_with(|c: char| c.is_alphanumeric() || c == '[');
            (has_name && host.chars().all(is_good)).then(|| format!("{scheme}://{rest}"))
        }
        "mailto" | "tel" => (!rest.is_empty()).then(|| format!("{scheme}:{rest}")),
        _ => None,
    }
}

/// Reads a color such as `#1a2b3c`, with 3, 4, 6 or 8 digits.
pub fn color(text: &str) -> Option<String> {
    let digits = text.strip_prefix('#')?;
    let is_good =
        matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    is_good.then(|| format!("#{}", digits.to_ascii_lowercase()))
}

/// Reads a length such as `1.5rem`, `50%` or `0`.
pub fn length(text: &str) -> Option<String> {
    let end = text.find(|c: char| !matches!(c, '0'..='9' | '.' | '-')).unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let has_digits = number.starts_with(|c: char| c.is_ascii_digit() || c == '-')
        && number.ends_with(|c: char| c.is_ascii_digit());
    let number: f64 = number.parse().ok().filter(|n: &f64| has_digits && n.abs() <= MAX_LENGTH)?;
    let is_good = UNITS.contains(&unit) || (unit.is_empty() && number == 0.0);
    is_good.then(|| format!("{}{unit}", if number == 0.0 { 0.0 } else { number }))
}

/// Reads a day such as `2026-12-27`.
pub fn date(text: &str) -> Option<String> {
    text.parse::<honk_core::Date>().ok().map(|date| date.to_string())
}

/// Writes a text for a page, also inside an attribute with double quotes.
///
/// A parser changes `\0` and `\r`, so they are changed here in the same way.
pub(crate) fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\0' => out.push('\u{fffd}'),
            '\r' => out.push('\n'),
            c => out.push(c),
        }
    }
}

/// Changes JSON so that it can stand inside a script of a page. The value stays the same: these
/// characters are only possible inside a text of JSON.
pub fn json_for_page(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                // Writing to a String cannot fail.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_goes_where_it_says() {
        for good in [
            "https://a.example/b?c=d&e#f",
            "http://a.example:8080",
            "/",
            "/a/b",
            "#part",
            "mailto:a@b.example",
            "tel:+4912345",
            "https://münchen.example/ä",
            "https://[::1]/",
        ] {
            assert_eq!(url(good).as_deref(), Some(good));
        }
        assert_eq!(url("HTTPS://a.example").as_deref(), Some("https://a.example"));
        for bad in [
            "",
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "data:text/html,x",
            "//a.example",
            "/\\a.example",
            "/\t/a.example",
            "\\\\a.example",
            "java\nscript:x",
            " https://a.example",
            "https:a.example",
            "https:///a.example",
            "https://",
            "https://good.example@bad.example",
            "https://a:b@c.example",
            "https://a%2eb.example/",
            "vbscript:x",
            "blob:https://a",
            "a.html",
            "mailto:",
            "https://a\u{202e}b.example",
        ] {
            assert_eq!(url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn colors_and_lengths_have_only_their_own_characters() {
        assert_eq!(color("#ABC").as_deref(), Some("#abc"));
        assert_eq!(color("#11223344").as_deref(), Some("#11223344"));
        for bad in ["abc", "#ab", "#abcde", "#12345g", "#fff;x:y", "red", "url(x)"] {
            assert_eq!(color(bad), None, "{bad}");
        }
        for (text, same) in [
            ("1.50rem", "1.5rem"),
            ("-2px", "-2px"),
            ("0", "0"),
            ("-0", "0"),
            ("007px", "7px"),
            ("50%", "50%"),
        ] {
            assert_eq!(length(text).as_deref(), Some(same));
        }
        for bad in [
            "",
            "px",
            "1",
            "1e9px",
            "1..2px",
            "--1px",
            "1px;x",
            "calc(1px)",
            "999999px",
            ".5px",
            "1.px",
            "NaNpx",
            "1 px",
        ] {
            assert_eq!(length(bad), None, "{bad}");
        }
    }
}
