//! The list of the databases that one `honk web-view` opened.
//!
//! Each database has its own process and its own address, so a session of one page works for one database.
//! The list has only names and addresses. An address gives no access: each page needs a session.
//!
//! The process that started this one sends the list, see [`super::home`].

use std::sync::{Mutex, PoisonError};

use anyhow::{Result, bail};
use honk_connections::Origin;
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
    /// Where the database is, in one word.
    pub origin: Origin,
    /// `None` after the database stopped.
    pub address: Option<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Replaces the list.
    pub fn set(&self, list: List) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = list;
    }

    /// The place of the database that this process has.
    pub fn here(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).here
    }

    pub fn json(&self) -> Json {
        json!(&*self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl List {
    /// Refuses a list that a page must not get.
    pub fn check(&self) -> Result<()> {
        if self.databases.len() > MOST || self.here >= self.databases.len() {
            bail!("the number of databases is not possible");
        }
        for Shown { name, address, .. } in &self.databases {
            if name.is_empty() || name.chars().count() > MOST_NAME || name.contains(is_hidden) {
                bail!("a name is not possible");
            }
            if address.as_ref().is_some_and(|address| !is_address(address)) {
                bail!("an address is not possible");
            }
        }
        Ok(())
    }
}

/// A page shows a name between its own texts, so nothing in it can hide or turn them around.
pub fn name(text: &str) -> String {
    shown(text).chars().take(MOST_NAME).collect()
}

/// The text with a visible sign in the place of each hidden character.
pub fn shown(text: &str) -> String {
    text.chars().map(|c| if is_hidden(c) { char::REPLACEMENT_CHARACTER } else { c }).collect()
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
    use crate::web::home::message::{self, Down};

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
    fn a_list_that_is_not_possible_does_not_get_in() {
        let shown = |name: &str| Shown {
            origin: Origin::GCloud,
            name: name.into(),
            address: Some(format!("http://{LABEL}.localhost:7700/")),
        };
        let read =
            |list: &List| Down::read(message::line(&json!({ "list": list })).unwrap().as_bytes());
        let all = vec![shown("shop"), Shown { address: None, ..shown("Büro <b>\"1\"</b>") }];
        let good = List { here: 1, databases: all.clone() };
        assert_eq!(read(&good).unwrap(), Down::List(good.clone()));
        let list = |here, databases| List { here, databases };
        for bad in [
            list(2, all),
            list(0, vec![]),
            list(0, vec![shown("shop"); MOST + 1]),
            list(0, vec![shown("")]),
            list(0, vec![shown("a\u{202e}b")]),
            list(0, vec![shown("a\nb")]),
            list(0, vec![shown(&"x".repeat(MOST_NAME + 1))]),
            list(0, vec![Shown { address: Some("http://evil.example/".into()), ..shown("a") }]),
        ] {
            assert!(read(&bad).is_err(), "{bad:?}");
        }
        let text = message::line(&json!({ "list": good })).unwrap();
        for (from, to) in
            [("\"here\":1", "\"here\":-1"), ("\"here\"", "\"more\":1,\"here\""), ("}\n", "}")]
        {
            let bad = text.replace(from, to);
            assert!(bad != *text && Down::read(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_largest_list_fits_and_each_name_is_good() {
        let name = name(&"\"🦞\u{200b}\n".repeat(MOST_NAME));
        let address = Some(format!("http://{LABEL}.localhost:65535/"));
        let list = List {
            here: MOST - 1,
            databases: vec![Shown { name, origin: Origin::Local, address }; MOST],
        };
        Down::read(message::line(&Down::List(list)).unwrap().as_bytes()).unwrap();
    }
}
