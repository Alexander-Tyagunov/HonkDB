//! Output for a terminal. Text of a database must not control it.

use std::fmt::Arguments;
use std::io::{self, IsTerminal, Write};

/// The standard output. It shows each control character as `\u009b`, except line ends and tabs.
/// In JSON this is the same value.
pub struct Out;

pub fn out() -> Out {
    Out
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        io::stdout().write_all(clean(&String::from_utf8_lossy(bytes)).as_bytes())?;
        Ok(bytes.len())
    }

    /// Makes one text of all parts, so a character is never in two of them.
    fn write_fmt(&mut self, text: Arguments<'_>) -> io::Result<()> {
        io::stdout().write_all(clean(&text.to_string()).as_bytes())
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stdout().flush()
    }
}

/// The standard output for a file format. In a pipe or a file, each byte must stay.
pub fn data() -> Box<dyn Write + Send> {
    if io::stdout().is_terminal() { Box::new(Out) } else { Box::new(io::stdout()) }
}

pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() && !matches!(c, '\n' | '\t') {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_control_character_gets_through() {
        let all: String = (0..0x100).filter_map(char::from_u32).collect();
        let shown = clean(&all);
        assert!(shown.chars().all(|c| !c.is_control() || c == '\n' || c == '\t'));
        assert_eq!(clean("a\u{9b}31m\u{7f}\u{1b}ü\n"), "a\\u009b31m\\u007f\\u001bü\n");
    }
}
