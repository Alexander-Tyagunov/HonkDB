//! The documents of LobsterDB, from the program itself: they belong to its version and need no network.
//!
//! An address is only a key into this text. It never becomes the name of a file or a place on the
//! web, and no value of a database is here.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// `scripts/docs.py` makes this file from the pages in `docs/`.
const TEXT: &str = include_str!("../../../docs/agent/docs.json");
const MAX_WORDS: usize = 20;
/// The most bytes that a search shows of a section, in complete lines.
const EXCERPT: usize = 320;
/// The bytes before the first word, when one line is longer than that.
const BEFORE: usize = 80;
/// Before the address of a section in a link to the help of the web app.
const MARK: &str = "#help/";

/// All documents of one version.
#[derive(Deserialize)]
pub struct Docs {
    /// The version of LobsterDB that they are about.
    pub version: String,
    /// In the order for reading.
    pub pages: Vec<Page>,
    /// In the order of the pages.
    pub sections: Vec<Section>,
    /// Addresses that went away, with the new ones.
    pub moved: BTreeMap<String, String>,
}

/// One page. Its sections have the text.
#[derive(Deserialize)]
pub struct Page {
    /// Its address.
    pub page: String,
    /// Its first heading.
    pub title: String,
    /// The group of the page.
    pub part: String,
    /// One sentence about the page.
    pub description: String,
    /// The file in the repository.
    pub source: String,
}

/// The text below one heading.
#[derive(Deserialize)]
pub struct Section {
    /// The page, or the page and the heading, such as `limits#queries`.
    pub address: String,
    /// The address of its page.
    pub page: String,
    /// The page and the headings above the section, with ` > ` between them.
    pub title: String,
    /// Markdown.
    pub text: String,
}

/// A section that a search found.
pub struct Found {
    /// The section.
    pub section: &'static Section,
    /// The lines with the most of the words.
    pub text: String,
}

/// The first use reads the text, so a program that never needs it does not pay for it.
pub static DOCS: LazyLock<Docs> = LazyLock::new(|| {
    serde_json::from_str(TEXT)
        .expect("the documents are a part of the program, and a test reads them")
});

impl Docs {
    /// The section of an address, also of an earlier one.
    pub fn find(&self, address: &str) -> Option<&Section> {
        // A page without a text before its first heading starts with the section of that heading.
        let find = |address: &str| {
            let exact = self.sections.iter().find(|it| it.address == address);
            exact.or_else(|| self.sections.iter().find(|it| it.page == address))
        };
        find(address).or_else(|| find(self.moved.get(address)?))
    }

    /// The page with this address.
    pub fn page(&self, name: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.page == name)
    }

    /// The sections of a page, in the order for reading.
    pub fn sections_of(&self, page: &str) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(move |it| it.page == page)
    }

    /// What an answer writes after a statement from a section. `target` is its address, or a link to it.
    pub fn citation(&self, title: &str, target: &str) -> String {
        format!("[{title}]({target}), LobsterDB {}", self.version)
    }

    /// The section that a pasted citation, link or address names.
    pub fn cited(&self, text: &str) -> Option<&Section> {
        let text = text.trim();
        let is_named = |word: &&str| {
            word.contains('#') || *word == text || text.contains(&format!("({word})"))
        };
        let is_edge = |c: char| c.is_whitespace() || "()[],".contains(c);
        text.split(is_edge).filter(|word| !word.is_empty()).filter(is_named).find_map(|word| {
            match word.rsplit_once(MARK) {
                // A link writes the second # as %23.
                Some((_, address)) => self.find(&address.replace("%23", "#")),
                None => self.find(word),
            }
        })
    }

    /// At most `max` sections with the words of the text, the best one first.
    pub fn search(&'static self, text: &str, max: usize) -> Vec<Found> {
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
        let mut weights = Vec::with_capacity(words.len());
        for word in words {
            let counts: Vec<_> = sections
                .iter()
                .map(|(_, name, text)| {
                    6 * name.matches(word).count().min(1) + text.matches(word).count().min(4)
                })
                .collect();
            let having = counts.iter().filter(|count| **count > 0).count();
            // A word that is in most sections, such as "the", tells nothing.
            let weight = (sections.len() as f64 / having.max(1) as f64).ln();
            weights.push((word, weight));
            for (points, count) in points.iter_mut().zip(counts) {
                *points += weight * (count as f64).sqrt();
            }
        }
        let mut found: Vec<_> = sections.iter().zip(points).filter(|(_, it)| *it > 0.0).collect();
        found.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        found
            .iter()
            .take(max)
            .map(|((section, _, small), _)| Found {
                section,
                text: excerpt(&section.text, small, &weights),
            })
            .collect()
    }
}

/// The lines of the section that have the most of the words. `small` is the text in small letters.
fn excerpt(text: &str, small: &str, words: &[(&str, f64)]) -> String {
    let points = |has: u32| -> f64 {
        words.iter().enumerate().filter(|(i, _)| (has >> i) & 1 == 1).map(|(_, word)| word.1).sum()
    };
    // Each line has its end, one bit for each word in it, and their weight.
    let mut end = 0;
    let lines: Vec<_> = small
        .split_inclusive('\n')
        .map(|line| {
            end += line.len();
            let has = |i: usize| u32::from(line.contains(words[i].0)) << i;
            let has = (0..words.len()).fold(0, |all, i| all | has(i));
            (end, has, points(has))
        })
        .collect();
    let mut best = (0.0, 0.0);
    let (mut from, mut to) = (0, 0);
    let mut start = 0;
    for (i, first) in lines.iter().enumerate() {
        let next = lines[i + 1..].iter().take_while(|line| line.0 - start <= EXCERPT);
        let (mut end, mut has, mut sum) = *first;
        for line in next {
            (end, has, sum) = (line.0, has | line.1, sum + line.2);
        }
        // Different words count first. Then more of them in the same lines are better.
        let now = (points(has), sum);
        if i == 0 || now > best {
            (best, from, to) = (now, start, end);
        }
        start = first.0;
    }
    if to - from > EXCERPT {
        let line = &small[from..to];
        let at = words.iter().filter_map(|word| line.find(word.0)).min().unwrap_or(0);
        from = text.floor_char_boundary(from + at.saturating_sub(BEFORE));
        to = text.floor_char_boundary(to.min(from + EXCERPT));
    }
    let before = if from > 0 { "..." } else { "" };
    let after = if to < text.len() { "..." } else { "" };
    format!("{before}{}{after}", text[from..to].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_citation_names_its_section() {
        for section in &DOCS.sections {
            let link =
                format!("https://localhost:7700/#help/{}", section.address.replace('#', "%23"));
            for target in [&section.address, &link] {
                let cite = DOCS.citation(&section.title, target);
                for text in [target, &cite, &format!(" as {cite}\nsays. ")] {
                    let found = DOCS.cited(text).map(|it| &it.address);
                    assert_eq!(found, Some(&section.address), "{text}");
                }
            }
        }
        // The words of a search can have the name of a page.
        for text in ["", "limits of a query", "#", "nothing#here", "(x)", "https://a/#help/nothing"]
        {
            assert!(DOCS.cited(text).is_none(), "{text}");
        }
        for (from, to) in &DOCS.moved {
            assert_eq!(DOCS.cited(from).map(|it| &it.address), Some(to));
        }
    }

    fn part(text: &str, words: &[&str]) -> String {
        let words: Vec<_> = words.iter().map(|word| (*word, 1.0)).collect();
        excerpt(text, &text.to_ascii_lowercase(), &words)
    }

    #[test]
    fn a_search_shows_the_lines_with_the_most_words() {
        let row = |i: usize| format!("| Weight of box {i} | {i} kg, as a person can carry it |\n");
        let mut rows: Vec<_> = (0..40).map(row).collect();
        rows[25] = "| Height of a blue box | 3 m |\n".to_owned();
        let text = rows.concat();
        let found = part(&text, &["height", "blue", "box"]);
        assert!(found.contains("| Height of a blue box | 3 m |"), "{found}");
        // No row is cut, and the words of only one line do not win against more words.
        let is_row = |line: &str| rows.iter().any(|row| row.trim() == line);
        assert!(found.trim_matches('.').lines().all(is_row), "{found}");
        assert!(found.len() <= EXCERPT + 6, "{found}");
        assert!(part(&text, &["carry", "zzz"]).starts_with("| Weight of box 0 |"));
    }

    #[test]
    fn an_excerpt_is_cut_only_between_characters() {
        for shift in 0..4 {
            let text =
                format!("{}{}word {}", "a".repeat(shift), "\u{1f99e}".repeat(200), "é".repeat(900));
            let found = part(&text, &["word"]);
            assert!(found.contains("word") && found.len() <= EXCERPT + 6, "{found}");
        }
        assert_eq!(part("", &["word"]), "");
        assert_eq!(part("one line", &[]), "one line");
        assert_eq!(part("\n\n", &["word"]), "");
    }
}
