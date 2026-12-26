//! The documents of LobsterDB for an agent, from the program itself.
//!
//! An address is only a key into this text. It never becomes the name of a file or a place on the
//! web, and no value of a database is here.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::LazyLock;

use lobster_core::InputError;
use serde::Deserialize;
use serde_json::{Value as Json, json};

/// `scripts/docs.py` makes this file from the pages in `docs/`.
const TEXT: &str = include_str!("../../../../docs/agent/docs.json");
/// The most characters of a search. A question is shorter, and each word costs time.
const MAX_SEARCH: usize = 200;
/// The most characters of an address. A test checks that each address is shorter.
const MAX_ADDRESS: usize = 200;
const MAX_WORDS: usize = 20;
const MAX_FOUND: usize = 5;
/// The most bytes that a search shows of a section, in complete lines.
const EXCERPT: usize = 320;
/// The bytes before the first word, when one line is longer than that.
const BEFORE: usize = 80;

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
    part: String,
    description: String,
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

/// Read the documents of this version, or search in them. It needs no network and no database
///
/// Without an address, it lists the pages. An address is a page, such as limits, or one section of it,
/// such as limits#queries. An answer of an agent about LobsterDB can cite such an address.
#[derive(clap::Args)]
pub struct Args {
    /// A page or a section, for example query-guide#follow-a-link
    address: Option<String>,
    /// Look for these words
    #[arg(long, value_name = "WORDS", conflicts_with = "address")]
    search: Option<String>,
    /// Print the same JSON that an agent gets
    #[arg(long)]
    json: bool,
}

impl Args {
    /// The text for the terminal.
    pub fn run(self) -> Result<String, InputError> {
        if self.json {
            let request = Request { search: self.search, read: self.address };
            return Ok(request.answer()?.to_string());
        }
        let Some(words) = self.search else {
            return self.address.map_or_else(|| Ok(DOCS.list()), |address| DOCS.text(&address));
        };
        let answer = DOCS.search(&words)?;
        let text = |found: &Json, name: &str| found[name].as_str().unwrap_or_default().to_owned();
        let found = answer["found"].as_array().into_iter().flatten().map(|found| {
            let part = text(found, "text").replace('\n', "\n  ");
            format!("{}\n  lobster docs {}\n  {part}", text(found, "title"), text(found, "address"))
        });
        let found: Vec<_> = found.collect();
        if found.is_empty() {
            return Err(InputError::new("no section has these words").hint("use other words"));
        }
        Ok(found.join("\n\n"))
    }
}

/// The address of the web app, from the owner who starts the program. It never comes from a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAddress(String);

impl FromStr for WebAddress {
    type Err = String;

    /// Only `https://NAME` or `https://NAME:PORT`. An address without TLS has another name after each
    /// start, and nobody else may know that name.
    fn from_str(text: &str) -> Result<Self, String> {
        let wrong = "write https:// and the name, for example https://localhost:7700";
        let rest = text.strip_prefix("https://").ok_or(wrong)?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (name, port) = rest.split_once(':').unwrap_or((rest, "443"));
        let is_name = name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
        let is_port = port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port > 0);
        if !is_name || !is_port {
            return Err(wrong.into());
        }
        Ok(Self(format!("https://{rest}")))
    }
}

impl WebAddress {
    /// The link to a section. A second `#` in an address is not permitted, so it becomes `%23`.
    fn section(&self, address: &str) -> String {
        format!("{}/#help/{}", self.0, address.replace('#', "%23"))
    }
}

impl Request {
    /// With the address of the web app, a citation is a link that opens the section there.
    pub fn answer_for(&self, web: Option<&WebAddress>) -> Result<Json, InputError> {
        let mut answer = self.answer()?;
        if let (Some(web), Some(address)) = (web, answer["address"].as_str()) {
            let link = web.section(address);
            answer["cite"] = citation(answer["title"].as_str().unwrap_or_default(), &link).into();
        }
        Ok(answer)
    }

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
        if is_longer(address, MAX_ADDRESS) {
            let error = InputError::new(format!("an address has at most {MAX_ADDRESS} characters"));
            return Err(error.hint("use search to find the address of a section"));
        }
        // A page without a text before its first heading starts with the section of that heading.
        let find = |address: &str| {
            let is_page = |it: &&Section| it.page == address;
            let exact = self.sections.iter().find(|it| it.address == address);
            exact.or_else(|| self.sections.iter().find(is_page))
        };
        let section =
            find(address).or_else(|| find(self.moved.get(address)?)).ok_or_else(|| {
                let known = self.sections.iter().map(|section| section.address.as_str());
                InputError::unknown("section", address, known)
            })?;
        let source = self.pages.iter().find(|page| page.page == section.page);
        let mut answer = json!({
            "address": section.address, "title": section.title,
            "source": source.map(|page| &page.source), "version": self.version,
            "text": section.text, "cite": citation(&section.title, &section.address),
        });
        // The start of a page is short. The rest has addresses of its own.
        if address == section.page {
            let rest = self.sections.iter().filter(|it| it.page == section.page).skip(1);
            answer["more"] = rest.map(|it| it.address.as_str()).collect();
        }
        Ok(answer)
    }

    /// The pages with their descriptions.
    fn list(&self) -> String {
        let mut out = format!("The documents of LobsterDB {}\n", self.version);
        let mut part = "";
        for page in &self.pages {
            if page.part != part {
                part = &page.part;
                out += &format!("\n{part}\n");
            }
            out += &format!("  {:<18} {}\n", page.page, page.description);
        }
        out + "\nRead one: lobster docs query-guide\nSearch:   lobster docs --search \"open orders\""
    }

    /// A complete page for its name, or one section for its address.
    fn text(&self, address: &str) -> Result<String, InputError> {
        self.read(address)?;
        let address = self.moved.get(address).map_or(address, |now| now);
        let is_wanted = |it: &&Section| it.address == address || it.page == address;
        let parts =
            self.sections.iter().filter(is_wanted).map(|section| {
                format!("{}\n[{}]\n\n{}", section.title, section.address, section.text)
            });
        Ok(parts.collect::<Vec<_>>().join("\n\n\n"))
    }

    fn search(&self, text: &str) -> Result<Json, InputError> {
        if is_longer(text, MAX_SEARCH) {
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
        let found: Vec<_> = found
            .iter()
            .take(MAX_FOUND)
            .map(|((section, _, small), _)| {
                json!({
                    "address": section.address, "title": section.title,
                    "text": excerpt(&section.text, small, &weights),
                })
            })
            .collect();
        Ok(json!({ "version": self.version, "found": found }))
    }
}

/// Reads no more than `max` characters and one, however long the text is.
fn is_longer(text: &str, max: usize) -> bool {
    text.chars().nth(max).is_some()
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

/// What an answer writes after a statement from a section. The help of the web app has the same form, and
/// opens the section when a person pastes it there.
fn citation(title: &str, target: &str) -> String {
    format!("[{title}]({target}), LobsterDB {}", DOCS.version)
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
        for page in &DOCS.pages {
            assert!(ask(json!({ "read": page.page })).unwrap()["more"].is_array());
        }
        for (from, to) in &DOCS.moved {
            assert_eq!(ask(json!({ "read": from })).unwrap()["address"], **to);
        }
    }

    #[test]
    fn an_answer_has_its_citation() {
        let answer = ask(json!({ "read": "query-guide#follow-a-link" })).unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let cite = format!(
            "[Learn LobsterQuery > Follow a link](query-guide#follow-a-link), LobsterDB {version}"
        );
        assert_eq!(answer["cite"], cite);
        assert_eq!(answer.get("more"), None);
        let page = ask(json!({ "read": "query-guide" })).unwrap();
        for address in page["more"].as_array().unwrap() {
            ask(json!({ "read": address })).unwrap();
        }
        assert!(page["more"].as_array().unwrap().len() > 5);
    }

    #[test]
    fn a_citation_is_a_link_when_the_owner_gave_the_address() {
        let ask = |address: &str| {
            let web: WebAddress = "https://localhost:7700/".parse().unwrap();
            let request: Request = serde_json::from_value(json!({ "read": address })).unwrap();
            request.answer_for(Some(&web)).unwrap()["cite"].as_str().unwrap().to_owned()
        };
        let link = "](https://localhost:7700/#help/query-guide%23follow-a-link), LobsterDB ";
        assert!(ask("query-guide#follow-a-link").contains(link));
        assert!(ask("limits").contains("](https://localhost:7700/#help/limits), "));
    }

    #[test]
    fn an_address_of_the_web_app_has_only_a_name_and_a_port() {
        for good in ["https://localhost:7700", "https://db.example.com", "https://localhost/"] {
            good.parse::<WebAddress>().unwrap();
        }
        for bad in [
            "",
            "localhost:7700",
            "http://localhost:7700",
            "https://",
            "https://:7700",
            "https://a:0",
            "https://a:",
            "https://a:70000",
            "https://a:+1",
            "https://a:1:2",
            "https://a@b",
            "https://a/b",
            "https://a#b",
            "https://a?b",
            "https://a)b",
            "https://a b",
            "https://a\nb",
            "https://-a",
            "https://a//",
            "javascript:alert(1)",
        ] {
            assert!(bad.parse::<WebAddress>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_command_reads_and_searches() {
        let run = |address: Option<&str>, search: Option<&str>, json| {
            let own = |text: Option<&str>| text.map(str::to_owned);
            Args { address: own(address), search: own(search), json }.run()
        };
        let list = run(None, None, false).unwrap();
        assert!(DOCS.pages.iter().all(|page| list.contains(&page.description)));
        let page = run(Some("query-guide"), None, false).unwrap();
        assert!(page.contains("[query-guide]") && page.contains("[query-guide#follow-a-link]"));
        let section = run(Some("query-guide#follow-a-link"), None, false).unwrap();
        assert!(section.starts_with("Learn LobsterQuery > Follow a link\n"), "{section}");
        assert!(page.contains(&section));
        assert!(run(None, Some("follow a link"), false).unwrap().contains("  lobster docs "));
        assert!(run(None, Some("zzzzqqqq"), false).is_err());
        let error = run(Some("query-guide#nothing"), None, false).unwrap_err();
        assert!(error.message.starts_with("unknown section"), "{error}");
        let json: Json = serde_json::from_str(&run(Some("limits"), None, true).unwrap()).unwrap();
        assert_eq!(json["address"], "limits");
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
    fn an_address_has_a_limit() {
        let moved = DOCS.moved.iter().flat_map(|(old, new)| [old, new]);
        for address in DOCS.sections.iter().map(|section| &section.address).chain(moved) {
            assert!(!is_longer(address, MAX_ADDRESS / 2), "{address}");
        }
        for (address, is_known_length) in [
            ("é".repeat(MAX_ADDRESS), true),
            ("é".repeat(MAX_ADDRESS + 1), false),
            ("a".repeat(1_000_000), false),
        ] {
            let error = ask(json!({ "read": address })).unwrap_err();
            assert_eq!(error.message.starts_with("unknown section"), is_known_length);
            assert!(is_known_length || !error.to_string().contains(&address[..10]), "{error}");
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
