//! The documents of LobsterDB for an agent, from the program itself.
//!
//! An address is only a key into this text. It never becomes the name of a file or a place on the
//! web, and no value of a database is here.

use std::str::FromStr;

use lobster_core::InputError;
use lobster_docs::{DOCS, Found};
use serde::Deserialize;
use serde_json::{Value as Json, json};

/// The most characters of a search. A question is shorter, and each word costs time.
const MAX_SEARCH: usize = 200;
/// The most characters of an address. A test checks that each address is shorter.
const MAX_ADDRESS: usize = 200;
const MAX_FOUND: usize = 5;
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
            return self.address.map_or_else(|| Ok(list()), |address| text(&address));
        };
        let found = search(&words)?.into_iter().map(|Found { section, text }| {
            let text = text.replace('\n', "\n  ");
            format!("{}\n  lobster docs {}\n  {text}", section.title, section.address)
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
    /// The address of the web app, without a `/` at its end.
    pub fn text(&self) -> &str {
        &self.0
    }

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
            answer["cite"] =
                DOCS.citation(answer["title"].as_str().unwrap_or_default(), &link).into();
        }
        Ok(answer)
    }

    pub fn answer(&self) -> Result<Json, InputError> {
        match (&self.search, &self.read) {
            (Some(words), None) => {
                let found = search(words)?.into_iter().map(|Found { section, text }| {
                    json!({ "address": section.address, "title": section.title, "text": text })
                });
                Ok(json!({ "version": DOCS.version, "found": found.collect::<Vec<_>>() }))
            }
            (None, Some(address)) => read(address),
            _ => Err(InputError::new("use either search or read")),
        }
    }
}

fn read(address: &str) -> Result<Json, InputError> {
    if is_longer(address, MAX_ADDRESS) {
        let error = InputError::new(format!("an address has at most {MAX_ADDRESS} characters"));
        return Err(error.hint("use search to find the address of a section"));
    }
    let section = DOCS.find(address).ok_or_else(|| {
        let known = DOCS.sections.iter().map(|section| section.address.as_str());
        InputError::unknown("section", address, known)
    })?;
    let mut answer = json!({
        "address": section.address, "title": section.title,
        "source": DOCS.page(&section.page).map(|page| &page.source), "version": DOCS.version,
        "text": section.text, "cite": DOCS.citation(&section.title, &section.address),
    });
    // The start of a page is short. The rest has addresses of its own.
    if address == section.page {
        let rest = DOCS.sections_of(&section.page).skip(1);
        answer["more"] = rest.map(|it| it.address.as_str()).collect();
    }
    Ok(answer)
}

/// The pages with their descriptions.
fn list() -> String {
    let mut out = format!("The documents of LobsterDB {}\n", DOCS.version);
    let mut part = "";
    for page in &DOCS.pages {
        if page.part != part {
            part = &page.part;
            out += &format!("\n{part}\n");
        }
        out += &format!("  {:<18} {}\n", page.page, page.description);
    }
    out + "\nRead one: lobster docs query-guide\nSearch:   lobster docs --search \"open orders\""
}

/// A complete page for its name, or one section for its address.
fn text(address: &str) -> Result<String, InputError> {
    read(address)?;
    let address = DOCS.moved.get(address).map_or(address, |now| now);
    let parts = DOCS.sections.iter().filter(|it| it.address == address || it.page == address);
    let parts = parts
        .map(|section| format!("{}\n[{}]\n\n{}", section.title, section.address, section.text));
    Ok(parts.collect::<Vec<_>>().join("\n\n\n"))
}

fn search(words: &str) -> Result<Vec<Found>, InputError> {
    if is_longer(words, MAX_SEARCH) {
        let error = InputError::new(format!("a search has at most {MAX_SEARCH} characters"));
        return Err(error.hint("use only the important words"));
    }
    Ok(DOCS.search(words, MAX_FOUND))
}

/// Reads no more than `max` characters and one, however long the text is.
fn is_longer(text: &str, max: usize) -> bool {
    text.chars().nth(max).is_some()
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
