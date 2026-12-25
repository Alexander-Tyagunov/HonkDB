//! Splits query text into tokens.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::ast::{Literal, Span};
use crate::error::InputError;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token {
    Word(String),
    Text(String),
    /// Digits with an optional fraction and exponent. The parser selects the type.
    Number(String),
    Symbol(&'static str),
    /// `$name`, a value that comes with the query.
    Param(String),
    /// The value of a parameter.
    Value(Arc<Literal>),
    List(Arc<[Arc<Literal>]>),
    End,
}

/// Longer symbols come first, so `<=` is not read as `<`.
const SYMBOLS: [&str; 27] = [
    "||", "&&", "==", "!=", "<>", "<=", ">=", "|", "=", "<", ">", "!", "+", "-", "*", "/", "(",
    ")", "[", "]", ",", ".", ";", "%", "{", "}", ":",
];

pub(crate) fn tokenize(text: &str) -> Result<Vec<(Token, Span)>, InputError> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let start = at;
        let rest = &text[at..];
        let token = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if c == '#' {
            at += rest.find('\n').unwrap_or(rest.len());
            continue;
        } else if c.is_alphabetic() || c == '_' {
            let len = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
            at += len;
            Token::Word(rest[..len].to_owned())
        } else if c.is_ascii_digit() {
            let len = number_len(rest);
            at += len;
            Token::Number(rest[..len].replace('_', ""))
        } else if c == '$' {
            let name = &rest[1..];
            let len = name.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(name.len());
            if len == 0 {
                let error = InputError::new("$ needs the name of a parameter");
                return Err(error.hint("for example: status = $status").at(at..at + 1));
            }
            at += 1 + len;
            Token::Param(name[..len].to_owned())
        } else if c == '"' || c == '\'' {
            // `\d` has a meaning in a pattern, so its text keeps each backslash.
            let is_pattern = matches!(tokens.last(), Some((Token::Word(word), _))
                if word.eq_ignore_ascii_case("matches"));
            let read = if is_pattern { quoted_pattern } else { quoted };
            let (value, len) = read(rest, c).ok_or_else(|| {
                InputError::new("the text has no closing quote").at(start..text.len())
            })?;
            at += len;
            Token::Text(value)
        } else if let Some(symbol) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) {
            at += symbol.len();
            Token::Symbol(symbol)
        } else {
            let error = InputError::new(format!("unexpected character '{c}'"));
            return Err(error.at(at..at + c.len_utf8()));
        };
        tokens.push((token, start..at));
    }
    tokens.push((Token::End, text.len()..text.len()));
    Ok(tokens)
}

/// All words of a query or an expression: the names in it, and the words of the language. A word in
/// quotes or in a comment is not one of them.
///
/// # Errors
///
/// Returns an error when the text has a character or an open quote that no query can have.
pub fn words(text: &str) -> Result<BTreeSet<String>, InputError> {
    let words = tokenize(text)?.into_iter().filter_map(|(token, _)| match token {
        Token::Word(word) => Some(word),
        _ => None,
    });
    Ok(words.collect())
}

fn number_len(text: &str) -> usize {
    let digits = |s: &str| s.bytes().take_while(|b| b.is_ascii_digit() || *b == b'_').count();
    let whole = digits(text);
    let len = match text[whole..].strip_prefix('.').map(digits) {
        Some(fraction) if fraction > 0 => whole + 1 + fraction,
        _ => whole,
    };
    let Some(exponent) = text[len..].strip_prefix(['e', 'E']) else { return len };
    let unsigned = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    // Without a digit, the `e` starts a word.
    if !unsigned.starts_with(|c: char| c.is_ascii_digit()) {
        return len;
    }
    text.len() - unsigned.len() + digits(unsigned)
}

/// The number of patterns in an expression or a rule. A text that is not valid has none.
pub(crate) fn count_patterns(text: &str) -> usize {
    let tokens = tokenize(text).unwrap_or_default();
    let is_pattern = |pair: &&[(Token, Span)]| {
        let is_matches = matches!(&pair[0].0, Token::Word(w) if w.eq_ignore_ascii_case("matches"));
        is_matches && matches!(&pair[1].0, Token::Text(_))
    };
    tokens.windows(2).filter(is_pattern).count()
}

/// Reads a quoted pattern. Only a backslash before the closing kind of quote goes away.
fn quoted_pattern(text: &str, quote: char) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                let next = chars.next()?.1;
                if next != quote {
                    value.push('\\');
                }
                value.push(next);
            }
            c if c == quote => return Some((value, at + 1)),
            c => value.push(c),
        }
    }
    None
}

/// Reads quoted text with `\n`, `\t`, `\\` and escaped quotes. Returns the value and its length.
fn quoted(text: &str, quote: char) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => value.push(match chars.next()?.1 {
                'n' => '\n',
                't' => '\t',
                other => other,
            }),
            c if c == quote => return Some((value, at + 1)),
            c => value.push(c),
        }
    }
    None
}
