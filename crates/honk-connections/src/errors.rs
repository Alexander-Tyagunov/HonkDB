//! What `ssh` and the program of a tunnel say when a connection does not start.

use std::io::Read;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::access::{self, NO_TOKEN};
use crate::google;
use crate::text::shown;

/// The most text that is kept.
const MOST_TEXT: usize = 4096;
/// `ssh` ends in this time after the program.
const LAST_TEXT: Duration = Duration::from_secs(3);

/// What `ssh` says. A thread reads it all the time, or a full pipe would stop `ssh`.
pub struct Errors {
    text: Arc<Mutex<Vec<u8>>>,
    /// Ends with the last program that can write.
    end: Receiver<()>,
}

impl Errors {
    /// Reads until the last program that can write ends.
    pub fn read(mut from: impl Read + Send + 'static) -> Self {
        let text = Arc::<Mutex<Vec<u8>>>::default();
        let (sender, end) = mpsc::channel();
        let shared = Arc::clone(&text);
        thread::spawn(move || {
            let _sender = sender;
            let mut part = [0; 1024];
            while let Ok(size @ 1..) = from.read(&mut part) {
                let mut text = shared.lock().unwrap_or_else(PoisonError::into_inner);
                let size = size.min(MOST_TEXT - text.len());
                text.extend_from_slice(&part[..size]);
            }
        });
        Self { text, end }
    }

    /// Adds the text to the reason of an end, and what a person can do about it.
    pub fn add_to(&self, reason: String) -> String {
        let _ = self.end.recv_timeout(LAST_TEXT);
        explain(
            reason,
            &String::from_utf8_lossy(&self.text.lock().unwrap_or_else(PoisonError::into_inner)),
        )
    }
}

/// Between the words for a person and the text of a program. A window closes what is after it.
pub const DETAILS: &str = "\n\nDetails:\n";

/// What `ssh` wants to know from the person. `key` is the file of a private key whose passphrase nobody gave.
pub fn question(question: &str, key: Option<&str>) -> String {
    match key {
        Some(key) => format!(
            "Your private key {} has a passphrase. Write it in the field for the password or the passphrase.\nThen SSH \
             asked: {}",
            shown(key),
            shown(question)
        ),
        None => format!("SSH needs an answer, or refused the one that it got: {}", shown(question)),
    }
}

/// Without a public name, a computer has only its address.
pub const UNKNOWN: &str = "Nobody knows a server with this name. Write its address, for example 203.0.113.10. The page of your cloud \
     shows it as the external or public IP address.";

/// `ssh` ignores such a key.
const OPEN_KEY: &str = "SSH did not use your private key, because other users of this computer can read it. Give only your own user the \
     right to read this file, and try again.";
/// Longer texts are closed at first, also without an advice.
const MOST_LINES: usize = 4;

fn explain(reason: String, text: &str) -> String {
    let text = shown(text.replace('\r', "").trim());
    if text.is_empty() {
        return reason;
    }
    let advice = if text.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        "\nThe key of that computer is not the one that this computer knows. Somebody can be between \
         you and the database. Do not connect, and ask the person who runs that computer."
    } else if text.contains("host key is known for") {
        "\nThis computer does not know that computer yet."
    } else if text.contains("UNPROTECTED PRIVATE KEY FILE") {
        OPEN_KEY
    } else if text.contains("Could not resolve hostname") {
        UNKNOWN
    } else {
        access::advice(&text).or_else(|| google::advice(&text)).unwrap_or_default()
    };
    let line = if advice.is_empty() || advice.starts_with('\n') { "" } else { "\n" };
    // The advice begins with this reason.
    let is_said = advice.starts_with(NO_TOKEN)
        && reason.trim_end_matches('.').eq_ignore_ascii_case(NO_TOKEN.trim_end_matches('.'));
    let (reason, line) = if is_said { (String::new(), "") } else { (reason, line) };
    // The frame of a warning has no words, and takes the room of the text.
    let is_frame = |line: &str| line.chars().all(|c| c == '@');
    let lines: Vec<_> = text.lines().filter(|line| !is_frame(line)).collect();
    // Without an advice, the text is all that a person has.
    let more =
        if advice.is_empty() && lines.len() <= MOST_LINES { "\n\nssh said:\n" } else { DETAILS };
    format!("{reason}{line}{advice}{more}{}", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_for_a_person_come_before_the_text_of_the_program() {
        let text = explain("The connection ended.".into(), "ERROR: (gcloud) PERMISSION_DENIED");
        let (words, details) = text.split_once(DETAILS).unwrap_or_default();
        assert!(words.contains("may not use this server"), "{text}");
        assert_eq!(details, "ERROR: (gcloud) PERMISSION_DENIED");
        // The reason and the advice can be the same words.
        let text = explain(NO_TOKEN.into(), "sudo: unknown user honkdb");
        assert_eq!(text.matches(NO_TOKEN).count(), 1, "{text}");
        let text = explain("The connection ended.".into(), "Connection refused");
        assert!(!text.contains(DETAILS) && text.contains("Connection refused"), "{text}");
        let text = explain("The connection ended.".into(), &"  File \"x.py\", line 1\n".repeat(9));
        assert!(text.starts_with("The connection ended.\n\nDetails:\n"), "{text}");
        let key =
            "@ WARNING: UNPROTECTED PRIVATE KEY FILE! @\nanna@db: Permission denied (publickey).";
        let text = explain("The server refused you.".into(), key);
        let (words, details) = text.split_once(DETAILS).unwrap_or_default();
        assert_eq!(words, format!("The server refused you.\n{OPEN_KEY}"));
        assert!(details.contains("Permission denied"));
    }
}
