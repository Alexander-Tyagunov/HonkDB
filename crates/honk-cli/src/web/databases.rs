//! The list of the databases that one `honk web-view` opened.
//!
//! Each database has its own process and its own address, so a session of one page works for one database.
//! The list has only names and addresses. An address gives no access: each page asks for a sign-in.
//!
//! The process that started this one sends the list at the standard input, one line of JSON for each new
//! state. A line that is not correct ends this process.

use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, bail};
use honk_core::is_invisible;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::term;

/// The most databases of one command.
pub const MOST: usize = 20;
/// The most bytes of one line.
pub const MOST_LINE: usize = 64 << 10;
/// The most characters of a name.
const MOST_NAME: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    pub name: String,
    /// `None` after the database stopped.
    pub address: Option<String>,
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// The place of the database that this process has.
    pub here: usize,
    pub databases: Vec<Shown>,
}

/// It is empty when the command opened one database.
#[derive(Default)]
pub struct Databases(Mutex<List>);

impl Databases {
    /// Replaces the list with the one of a line.
    pub fn set(&self, line: &[u8]) -> Result<()> {
        let list = List::read(line)?;
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = list;
        Ok(())
    }

    pub fn json(&self) -> Json {
        json!(&*self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl List {
    pub fn read(line: &[u8]) -> Result<Self> {
        if line.len() > MOST_LINE || !line.ends_with(b"\n") {
            bail!("the line is too long or has no end");
        }
        // The error of the library can repeat a part of the text.
        let list: Self = serde_json::from_slice(line).ok().context("it has another form")?;
        if list.databases.len() > MOST || list.here >= list.databases.len() {
            bail!("the number of databases is not possible");
        }
        for Shown { name, address } in &list.databases {
            if name.is_empty() || name.chars().count() > MOST_NAME || name.contains(is_hidden) {
                bail!("a name is not possible");
            }
            if address.as_ref().is_some_and(|address| !is_address(address)) {
                bail!("an address is not possible");
            }
        }
        Ok(list)
    }

    /// The line for the process of the database at `here`.
    pub fn line(here: usize, databases: &[Shown]) -> String {
        format!("{}\n", json!({ "here": here, "databases": databases }))
    }
}

/// A page shows a name between its own texts, so nothing in it can hide or turn them around.
pub fn name(text: &str) -> String {
    let shown = text.chars().take(MOST_NAME);
    shown.map(|c| if is_hidden(c) { char::REPLACEMENT_CHARACTER } else { c }).collect()
}

fn is_hidden(c: char) -> bool {
    term::is_hidden(c) || is_invisible(c)
}

/// The only form that [`super::guard::Site::address`] gives without TLS. A page makes a link from it.
pub fn is_address(text: &str) -> bool {
    let parts = text.strip_prefix("http://").and_then(|rest| rest.strip_suffix('/'));
    let Some((label, port)) = parts.and_then(|rest| rest.split_once(".localhost:")) else {
        return false;
    };
    let is_label =
        label.len() == 32 && label.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    // The text of the number must be the usual one: no sign and no zero in front.
    is_label && port.parse::<u16>().is_ok_and(|number| number > 0 && number.to_string() == port)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::web::guard::Site;

    const LABEL: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn the_address_of_a_site_is_the_only_form() {
        for port in [1, 80, 7700, 65535] {
            assert!(is_address(&Site::new(port, Some(LABEL)).address()));
            assert!(!is_address(&Site::new(port, None).address()));
        }
        let good = format!("http://{LABEL}.localhost:7700/");
        for bad in [
            good.replace("http:", "https:"),
            good.replace("http:", "javascript:"),
            good.replace("7700", "07700"),
            good.replace("7700", "+7700"),
            good.replace("7700", "0"),
            good.replace("7700", "65536"),
            good.replace("7700", ""),
            good.replace("a", "A"),
            good.replace("a", ""),
            good.replace(".localhost", ".localhost.evil.example"),
            good.replace("http://", "http://user@"),
            format!("{good}#web-view=1"),
            format!("{good}x"),
            format!(" {good}"),
            good.trim_end_matches('/').to_owned(),
            String::new(),
        ] {
            assert!(!is_address(&bad), "{bad}");
        }
    }

    #[test]
    fn a_line_that_is_not_correct_changes_nothing() {
        let shown = |name: &str| Shown {
            name: name.into(),
            address: Some(format!("http://{LABEL}.localhost:7700/")),
        };
        let all = [shown("shop"), Shown { address: None, ..shown("Büro <b>\"1\"</b>") }];
        let databases = Databases::default();
        assert_eq!(databases.json(), json!({ "here": 0, "databases": [] }));
        let good = List::line(1, &all);
        databases.set(good.as_bytes()).unwrap();
        let expected = json!({ "here": 1, "databases": all });
        assert_eq!(databases.json(), expected);

        let many = vec![shown("shop"); MOST + 1];
        for bad in [
            String::new(),
            "\n".into(),
            "{}\n".into(),
            good.trim_end().to_owned(),
            good.repeat(2),
            good.replace("7700/", "7700/x"),
            good.replace("\"here\":1", "\"here\":2"),
            good.replace("\"here\":1", "\"here\":-1"),
            good.replace("\"here\":1", "\"here\":1,\"more\":1"),
            good.replace("\"name\"", "\"password\":\"x\",\"name\""),
            List::line(0, &[]),
            List::line(0, &many),
            List::line(0, &[shown("")]),
            List::line(0, &[shown("a\u{202e}b")]),
            List::line(0, &[shown("a\nb")]),
            List::line(0, &[shown(&"x".repeat(MOST_NAME + 1))]),
            format!("{}{good}", " ".repeat(MOST_LINE)),
        ] {
            assert!(databases.set(bad.as_bytes()).is_err(), "{bad}");
            assert_eq!(databases.json(), expected);
        }
    }

    #[test]
    fn the_largest_list_fits_and_each_name_is_good() {
        let name = name(&"\"🦞\u{200b}\n".repeat(MOST_NAME));
        let address = Some(format!("http://{LABEL}.localhost:65535/"));
        let all = vec![Shown { name, address }; MOST];
        List::read(List::line(MOST - 1, &all).as_bytes()).unwrap();
    }
}
