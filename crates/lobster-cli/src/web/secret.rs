//! Tokens and passwords while the web server uses them.

use std::fmt;
use std::ops::Deref;

use serde::Deserialize;
use zeroize::Zeroizing;

/// A password from a request. Its memory is empty after its end.
#[derive(Deserialize)]
#[serde(from = "String")]
pub struct Password(Zeroizing<String>);

impl From<String> for Password {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl Deref for Password {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// A token for `lobster serve`. It never shows itself, and its memory is empty after its end.
pub struct ServerToken(Zeroizing<String>);

impl ServerToken {
    /// Refuses a text that could add a line to the head of a request.
    pub fn new(text: Zeroizing<String>) -> Option<Self> {
        let is_plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        (!text.is_empty() && text.len() <= 128 && text.bytes().all(is_plain)).then_some(Self(text))
    }

    /// Only the module that sends requests needs this.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ServerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServerToken(hidden)")
    }
}
