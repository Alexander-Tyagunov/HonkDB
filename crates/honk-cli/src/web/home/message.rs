//! What the start page and the process of a database say to each other, one line of JSON for each message.
//!
//! The pipe tells who asks: the message of a database has no name of it, so it cannot ask for another one.
//! A line in another form ends the process of the database.

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::web::clock::Moment;
use crate::web::databases::{List, MOST_LINE, is_address};

/// The most bytes of a message from a database.
pub const MOST_UP: usize = 4 << 10;

/// From the start page to a database.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Down {
    /// The address of the start page. It comes one time, before all others.
    Home(String),
    List(List),
    /// The answer to [`Up::Take`]. All reasons for a refusal look the same.
    Taken {
        ask: u64,
        given: Option<Given>,
    },
    /// The answer to [`Up::Leave`] and [`Up::Ping`].
    Done {
        ask: u64,
    },
    /// All sessions of this sign-in must end now, and an [`Up::Ended`] must follow.
    End {
        sign_in: String,
    },
    /// Somebody used the page of another database with this sign-in.
    Used {
        sign_in: String,
        at: Moment,
    },
    /// The person permitted exports from this database at the start page.
    Confirmed {
        sign_in: String,
        at: Moment,
    },
}

/// From a database to the start page.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Up {
    /// A page brought a code and the secret of its tab.
    Take {
        ask: u64,
        code: String,
        secret: String,
    },
    /// The person signs out.
    Leave {
        ask: u64,
        sign_in: String,
    },
    /// Is the start page there?
    Ping {
        ask: u64,
    },
    Used {
        sign_in: String,
        at: Moment,
    },
    Ended {
        sign_in: String,
    },
}

/// The permission for a session at one database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Given {
    pub sign_in: String,
    /// The time of the sign-in at the start page. The session ends as if it started then.
    pub start: Moment,
}

impl Down {
    pub fn read(line: &[u8]) -> Result<Self> {
        let message = read(line, MOST_LINE)?;
        match &message {
            Self::Home(address) if !is_address(address) => bail!("an address is not possible"),
            Self::List(list) => list.check()?,
            Self::Taken { given: Some(Given { sign_in, .. }), .. }
            | Self::End { sign_in }
            | Self::Used { sign_in, .. }
            | Self::Confirmed { sign_in, .. } => check_id(sign_in)?,
            _ => {}
        }
        Ok(message)
    }
}

impl Up {
    pub fn read(line: &[u8]) -> Result<Self> {
        let message = read(line, MOST_UP)?;
        match &message {
            Self::Take { code, secret, .. } if !is_secret(code) || !is_secret(secret) => {
                bail!("a code is not possible")
            }
            Self::Leave { sign_in, .. } | Self::Used { sign_in, .. } | Self::Ended { sign_in } => {
                check_id(sign_in)?;
            }
            _ => {}
        }
        Ok(message)
    }
}

pub fn line(message: &impl Serialize) -> Result<String> {
    Ok(format!("{}\n", serde_json::to_string(message)?))
}

fn read<T: DeserializeOwned>(line: &[u8], most: usize) -> Result<T> {
    if line.len() > most || !line.ends_with(b"\n") {
        bail!("the line is too long or has no end");
    }
    // The error of the library can repeat a part of the text.
    serde_json::from_slice(line).ok().context("it has another form")
}

/// 256 bits, as this program writes them.
pub fn is_secret(text: &str) -> bool {
    is_hex(text, 64)
}

fn check_id(text: &str) -> Result<()> {
    if is_hex(text, 32) { Ok(()) } else { bail!("a sign-in is not possible") }
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::web::clock::Hands;
    use crate::web::databases::Shown;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn each_message_comes_back_and_another_form_does_not() {
        let (sign_in, at) = (ID.to_owned(), Hands::still().clock().now());
        let address = format!("http://{ID}.localhost:7700/");
        let list = List {
            here: 0,
            databases: vec![Shown { name: "shop".into(), address: Some(address.clone()) }],
        };
        let given = Some(Given { sign_in: sign_in.clone(), start: at });
        for down in [
            Down::Home(address),
            Down::List(list),
            Down::Taken { ask: 1, given },
            Down::Taken { ask: u64::MAX, given: None },
            Down::Done { ask: 0 },
            Down::End { sign_in: sign_in.clone() },
            Down::Used { sign_in: sign_in.clone(), at },
            Down::Confirmed { sign_in: sign_in.clone(), at },
        ] {
            let text = line(&down).unwrap();
            assert_eq!(Down::read(text.as_bytes()).unwrap(), down);
            assert!(Up::read(text.as_bytes()).is_err() || text.starts_with("{\"used\""), "{text}");
        }
        let secret = ID.repeat(2);
        for up in [
            Up::Take { ask: 1, code: secret.clone(), secret },
            Up::Leave { ask: 1, sign_in: sign_in.clone() },
            Up::Ping { ask: 1 },
            Up::Used { sign_in: sign_in.clone(), at },
            Up::Ended { sign_in },
        ] {
            let text = line(&up).unwrap();
            assert_eq!(Up::read(text.as_bytes()).unwrap(), up);
            for bad in [
                text.trim_end().to_owned(),
                text.repeat(2),
                text.replacen("\":{", "\":{\"database\":1,", 1),
                text.replace(ID, &ID.replace('a', "A")).replace("ping", "Ping"),
                text.replace(ID, "").replace("ping", "pong"),
                format!("{}{text}", " ".repeat(MOST_UP)),
            ] {
                assert!(Up::read(bad.as_bytes()).is_err(), "{bad}");
            }
        }
        for bad in ["", "\n", "{}\n", "null\n", "\"ping\"\n"] {
            assert!(Up::read(bad.as_bytes()).is_err() && Down::read(bad.as_bytes()).is_err());
        }
        assert!(Down::read(b"{\"home\":\"http://evil.example/\"}\n").is_err());
    }
}
