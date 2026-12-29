//! What the start page and the process of a database say to each other, one line of JSON for each message.
//!
//! The pipe tells who asks: the message of a database has no name of it, so it cannot ask for another one.
//! A line in another form ends the process of the database.

use std::fmt;
use std::result::Result;

use anyhow::{Context, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize, Serializer};
use zeroize::Zeroizing;

use crate::web::clock::Moment;
use crate::web::databases::{List, MOST_LINE, is_address};

/// The most bytes of a message from a database. Only the rules of the roles can be long.
pub const MOST_UP: usize = 1 << 20;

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
    /// Which roles does the database have?
    Roles {
        ask: u64,
    },
    /// The person made a new role at the start page.
    AddRole {
        ask: u64,
        name: String,
        rule: String,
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
    /// The answer to [`Down::Roles`].
    Roles {
        ask: u64,
        found: Result<Found, String>,
    },
    /// The answer to [`Down::AddRole`], with the reason when there is no new role.
    RoleAdded {
        ask: u64,
        done: Result<(), String>,
    },
}

/// What a person can give a user in this database.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    pub roles: Vec<FoundRole>,
    /// The names of all collections but the memory.
    pub collections: Vec<String>,
    /// The name of the collection with the notes of agents.
    pub memory: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundRole {
    pub name: String,
    pub rule: String,
    /// Its rule does not work now, so its users can do nothing.
    pub is_broken: bool,
}

/// The permission for a session at one database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Given {
    pub sign_in: String,
    /// The time of the sign-in at the start page. The session ends as if it started then.
    pub start: Moment,
    /// The token for the server of this database, when it is from the key ring of the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<Hidden>,
}

/// A token on its way. It never shows itself, and its memory is empty after its end.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub struct Hidden(pub Zeroizing<String>);

impl From<String> for Hidden {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl Serialize for Hidden {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.0)
    }
}

impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hidden")
    }
}

impl Down {
    pub fn read(line: &[u8]) -> anyhow::Result<Self> {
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
    pub fn read(line: &[u8]) -> anyhow::Result<Self> {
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

/// A line can have a token, and one that grows would leave copies. A longer one never has a token.
pub fn line(message: &impl Serialize) -> anyhow::Result<Zeroizing<String>> {
    let mut line = Zeroizing::new(Vec::with_capacity(1024));
    serde_json::to_writer(&mut *line, message)?;
    line.push(b'\n');
    Ok(Zeroizing::new(std::str::from_utf8(&line)?.to_owned()))
}

fn read<T: DeserializeOwned>(line: &[u8], most: usize) -> anyhow::Result<T> {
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

fn check_id(text: &str) -> anyhow::Result<()> {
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
            databases: vec![Shown {
                name: "shop".into(),
                origin: honk_connections::Origin::Local,
                address: Some(address.clone()),
            }],
        };
        let given =
            Some(Given { sign_in: sign_in.clone(), start: at, token: Some(ID.to_owned().into()) });
        for down in [
            Down::Home(address),
            Down::List(list),
            Down::Taken { ask: 1, given },
            Down::Taken { ask: u64::MAX, given: None },
            Down::Done { ask: 0 },
            Down::End { sign_in: sign_in.clone() },
            Down::Used { sign_in: sign_in.clone(), at },
            Down::Confirmed { sign_in: sign_in.clone(), at },
            Down::Roles { ask: 1 },
            Down::AddRole { ask: 1, name: "a".into(), rule: "read shop".into() },
        ] {
            let text = line(&down).unwrap().to_string();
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
            Up::Roles { ask: 1, found: Ok(Found { memory: Some(ID.into()), ..Found::default() }) },
            Up::RoleAdded { ask: 1, done: Err(ID.into()) },
        ] {
            let text = line(&up).unwrap().to_string();
            assert_eq!(Up::read(text.as_bytes()).unwrap(), up);
            for bad in [
                text.trim_end().to_owned(),
                text.repeat(2),
                text.replacen("\":{", "\":{\"database\":1,", 1),
                text.replace(ID, &ID.replace('a', "A"))
                    .replace("ping", "Ping")
                    .replace("role", "Role"),
                text.replace(ID, "").replace("ping", "pong").replace("role", "rule"),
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
