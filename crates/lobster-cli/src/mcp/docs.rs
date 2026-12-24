//! The documents of LobsterDB for an agent, from the program itself.
//!
//! An address is only a key into this text. It never becomes the name of a file or a place on the
//! web, and no value of a database is here.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use lobster_core::InputError;
use serde::Deserialize;
use serde_json::{Value as Json, json};

/// `scripts/docs.py` makes this file from the pages in `docs/`.
const TEXT: &str = include_str!("../../../../docs/agent/docs.json");
/// The most characters of a search. A question is shorter, and each word costs time.
const MAX_SEARCH: usize = 200;
const MAX_WORDS: usize = 20;
const MAX_FOUND: usize = 5;
/// The bytes of text that a search shows before and after a word.
const BEFORE: usize = 80;
const AFTER: usize = 240;

#[derive(Deserialize)]
struct Docs {
    version: String,
    pages: Vec<Page>,
    sections: Vec<Section>,
    moved: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Page {
    page: String,
    source: String,
}

#[derive(Deserialize)]
struct Section {
    address: String,
    page: String,
    title: String,
    text: String,
}

/// The first call reads the text, so a client that never asks does not pay for it.
static DOCS: LazyLock<Docs> = LazyLock::new(|| {
    serde_json::from_str(TEXT)
        .expect("the documents are a part of the program, and a test reads them")
});

/// What an agent can ask: one of the two.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    search: Option<String>,
    read: Option<String>,
}

impl Request {
    pub fn answer(&self) -> Result<Json, InputError> {
        match (&self.search, &self.read) {
            (Some(words), None) => DOCS.search(words),
            (None, Some(address)) => DOCS.read(address),
            _ => Err(InputError::new("use either search or read")),
        }
    }
}

impl Docs {
    fn read(&self, address: &str) -> Result<Json, InputError> {
        let find = |address: &str| self.sections.iter().find(|it| it.address == address);
        let section =
            find(address).or_else(|| find(self.moved.get(address)?)).ok_or_else(|| {
                let known = self.sections.iter().map(|section| section.address.as_str());
                InputError::unknown("section", address, known)
            })?;
        let source = self.pages.iter().find(|page| page.page == section.page);
        Ok(json!({
            "address": section.address, "title": section.title,
            "source": source.map(|page| &page.source), "version": self.version,
            "text": section.text,
        }))
    }

    fn search(&self, text: &str) -> Result<Json, InputError> {
        if text.chars().count() > MAX_SEARCH {
            let error = InputError::new(format!("a search has at most {MAX_SEARCH} characters"));
            return Err(error.hint("use only the important words"));
        }
        let text = text.to_ascii_lowercase();
        let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.len() > 1);
        // "backups" must also find "backup".
        let words =
            words.map(|word| word.strip_suffix('s').filter(|it| it.len() > 2).unwrap_or(word));
        let words: Vec<&str> = words.take(MAX_WORDS).collect();
        // ASCII only, so that each place in the small text is the same place in the real one.
        let sections: Vec<_> = self
            .sections
            .iter()
            .map(|it| {
                // The address can have a word that the title does not, such as "backup".
                let name = format!("{} {}", it.title, it.address).to_ascii_lowercase();
                (it, name, it.text.to_ascii_lowercase())
            })
            .collect();
        let mut points = vec![0.0; sections.len()];
        for word in &words {
            let counts: Vec<_> = sections
                .iter()
                .map(|(_, name, text)| {
                    6 * name.matches(word).count().min(1) + text.matches(word).count().min(4)
                })
                .collect();
            let having = counts.iter().filter(|count| **count > 0).count();
            // A word that is in most sections, such as "the", tells nothing.
            let weight = (sections.len() as f64 / having.max(1) as f64).ln();
            for (points, count) in points.iter_mut().zip(counts) {
                *points += weight * (count as f64).sqrt();
            }
        }
        let mut found: Vec<_> = sections.iter().zip(points).filter(|(_, it)| *it > 0.0).collect();
        found.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        let found: Vec<_> = found
            .iter()
            .take(MAX_FOUND)
            .map(|((section, _, small), _)| {
                json!({
                    "address": section.address, "title": section.title,
                    "text": excerpt(&section.text, small, &words),
                })
            })
            .collect();
        Ok(json!({ "version": self.version, "found": found }))
    }
}

/// The part of the text around the longest word that is in it.
fn excerpt(text: &str, small: &str, words: &[&str]) -> String {
    let mut words = words.to_vec();
    words.sort_by_key(|word| std::cmp::Reverse(word.len()));
    let at = words.iter().find_map(|word| small.find(word)).unwrap_or(0);
    let start = text.floor_char_boundary(at.saturating_sub(BEFORE));
    let end = text.floor_char_boundary(at + AFTER);
    let before = if start > 0 { "..." } else { "" };
    let after = if end < text.len() { "..." } else { "" };
    format!("{before}{}{after}", text[start..end].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(request: Json) -> Result<Json, InputError> {
        serde_json::from_value::<Request>(request).unwrap().answer()
    }

    #[test]
    fn each_section_fits_into_an_answer() {
        for section in &DOCS.sections {
            let answer = ask(json!({ "read": section.address })).unwrap();
            assert!(answer.to_string().len() < super::super::answer::MAX_ANSWER);
            assert!(answer["source"].as_str().unwrap().ends_with(".md"), "{answer}");
        }
        for (from, to) in &DOCS.moved {
            assert_eq!(ask(json!({ "read": from })).unwrap()["address"], **to);
        }
    }

    #[test]
    fn an_address_is_only_a_key() {
        for address in [
            "",
            " ",
            "limits ",
            "Limits",
            "limits#",
            "limits.md",
            "docs/limits.md",
            "../limits",
            "../../etc/passwd",
            "/etc/passwd",
            "file:///etc/passwd",
            "http://127.0.0.1/limits",
            "//127.0.0.1/limits",
            "limits\0",
            "limits%23",
            "..\\limits",
            "~/.ssh/id_rsa",
            "{}",
            "*",
        ] {
            let error = ask(json!({ "read": address })).unwrap_err();
            assert!(error.message.starts_with("unknown section"), "{error}");
        }
    }

    #[test]
    fn a_search_finds_the_section() {
        for (words, address) in [
            ("largest file in a record", "limits"),
            ("how do I make a backup", "backup"),
            ("restore a backup", "backup"),
            ("undo a change", "server#history-and-undo"),
            ("tokens", "server#tokens"),
            ("does LobsterQuery have joins", "lobsterquery"),
            ("import an Excel file", "import"),
            ("encryption password", "encryption"),
            ("prompt injection", "security"),
        ] {
            let answer = ask(json!({ "search": words })).unwrap();
            let found = answer["found"].as_array().unwrap();
            assert!(found.len() <= MAX_FOUND && answer.to_string().len() < 4000, "{answer}");
            let is_there = |it: &Json| it["address"].as_str().unwrap().starts_with(address);
            assert!(found.iter().any(is_there), "{words}: {answer}");
        }
    }

    #[test]
    fn a_search_has_limits() {
        assert!(ask(json!({ "search": "a".repeat(201) })).is_err());
        for words in ["", "?!", "\u{202e}", "zzzzqqqq", &"ä ".repeat(100)] {
            ask(json!({ "search": words })).unwrap();
        }
        assert!(ask(json!({})).is_err());
        assert!(ask(json!({ "search": "a", "read": "limits" })).is_err());
    }
}
