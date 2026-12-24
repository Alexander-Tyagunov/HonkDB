//! Reads the words of one line of a recipe.

use lobster_core::InputError;
use serde_json::Value as Json;

use crate::source::column_name;
use crate::steps::Otherwise;

type Result<T> = std::result::Result<T, InputError>;

/// The part of a line that is not read yet.
pub struct Words<'l> {
    rest: &'l str,
}

impl<'l> Words<'l> {
    pub fn new(line: &'l str) -> Self {
        Self { rest: line.trim() }
    }

    /// A word of letters, digits and `_`.
    pub fn word(&mut self) -> Result<&'l str> {
        let end = self.rest.find(|c: char| !c.is_alphanumeric() && c != '_');
        let (word, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        if word.is_empty() {
            return Err(self.unexpected("a word"));
        }
        self.rest = rest.trim_start();
        Ok(word)
    }

    /// A text in quotes, as in JSON.
    pub fn text(&mut self) -> Result<String> {
        if !self.rest.starts_with('"') {
            return Err(self.unexpected("a text in quotes"));
        }
        let mut texts = serde_json::Deserializer::from_str(self.rest).into_iter::<String>();
        match texts.next() {
            Some(Ok(text)) => {
                self.rest = self.rest[texts.byte_offset()..].trim_start();
                Ok(text)
            }
            _ => Err(InputError::new("the text has no closing quote, or a wrong \\")),
        }
    }

    /// The name of a column, or its title in quotes.
    pub fn column(&mut self) -> Result<String> {
        if self.rest.starts_with('"') {
            return Ok(column_name(&self.text()?));
        }
        let mut name = self.word()?.to_owned();
        // A query calls the column of a link `customer.name`.
        while self.eat(".") {
            name = format!("{name}_{}", self.word()?);
        }
        Ok(column_name(&name))
    }

    /// Names with a comma between them.
    pub fn columns(&mut self) -> Result<Vec<String>> {
        let mut columns = vec![self.column()?];
        while self.eat(",") {
            let column = self.column()?;
            if columns.contains(&column) {
                return Err(InputError::new(format!("'{column}' is there twice")));
            }
            columns.push(column);
        }
        Ok(columns)
    }

    /// The text until the next space.
    pub fn until_space(&mut self) -> &'l str {
        let end = self.rest.find(char::is_whitespace).unwrap_or(self.rest.len());
        let (text, rest) = self.rest.split_at(end);
        self.rest = rest.trim_start();
        text
    }

    /// All of the rest.
    pub fn rest(&mut self) -> &'l str {
        std::mem::take(&mut self.rest)
    }

    /// Reads a word or a sign when it is the next one.
    pub fn eat(&mut self, next: &str) -> bool {
        let Some(rest) = self.rest.strip_prefix(next) else { return false };
        let is_word = next.ends_with(char::is_alphanumeric);
        if is_word && rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return false;
        }
        self.rest = rest.trim_start();
        true
    }

    pub fn expect(&mut self, next: &str) -> Result<()> {
        if self.eat(next) { Ok(()) } else { Err(self.unexpected(&format!("'{next}'"))) }
    }

    pub fn otherwise(&mut self) -> Result<Otherwise> {
        if !self.eat("or") {
            return Ok(Otherwise::Error);
        }
        self.expect("empty")?;
        Ok(Otherwise::Empty)
    }

    pub fn end(&self) -> Result<()> {
        if self.rest.is_empty() { Ok(()) } else { Err(self.unexpected("the end of the line")) }
    }

    fn unexpected(&self, expected: &str) -> InputError {
        if self.rest.is_empty() {
            return InputError::new(format!("the line ends before {expected}"));
        }
        let found: String = self.rest.chars().take(20).collect();
        InputError::new(format!("'{found}' is in the place of {expected}"))
    }
}

/// Writes a text as [`Words::text`] reads it. The result has no signs that control a terminal.
pub fn quoted(text: &str) -> String {
    let mut quoted = String::new();
    for c in Json::from(text).to_string().chars() {
        if c.is_control() {
            quoted.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            quoted.push(c);
        }
    }
    quoted
}
