//! The address `ssh://[user@]name[:port]`.
//!
//! The parts become arguments of `ssh`, and `ssh` puts them into the commands of its configuration, such
//! as `ProxyCommand`. A shell runs these. So only a few characters are good here, and none of them has a
//! meaning for a shell, for `ssh` or as the start of an option.

use std::fmt;
use std::net::Ipv6Addr;
use std::path::Path;

use anyhow::{Context, Result, bail};

const SCHEME: &str = "ssh://";
const MOST: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub user: Option<String>,
    /// A name, also one from `~/.ssh/config`, or an address without brackets.
    pub name: String,
    pub port: Option<u16>,
}

/// Also for an address with an error.
pub fn is_ssh(db: &Path) -> bool {
    starts_with(db, SCHEME)
}

pub fn starts_with(db: &Path, scheme: &str) -> bool {
    let start = db.as_os_str().as_encoded_bytes().get(..scheme.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(scheme.as_bytes()))
}

/// Reads the port of an address.
pub fn port(text: &str) -> Result<u16> {
    let is_number = text.bytes().all(|b| b.is_ascii_digit());
    let number = text.parse().ok().filter(|port| is_number && *port != 0);
    number.context("the port must be a number from 1 to 65535. Write IPv6 in [ ]")
}

impl Host {
    /// `None` is a path. No error repeats the text, because it can have a password.
    pub fn read(db: &Path) -> Result<Option<Self>> {
        if !is_ssh(db) {
            return Ok(None);
        }
        let text = db.to_str().and_then(|text| text.get(SCHEME.len()..));
        let text = text.context("the address has a character that is not possible in it")?;
        if text.len() > MOST {
            bail!("the address is longer than {MOST} bytes");
        }
        if text.contains(['/', '?', '#']) {
            bail!("write only ssh://HOST. The server has one database, so there is no path");
        }
        let (user, place) = match text.rsplit_once('@') {
            Some((user, _)) if user.contains(':') => {
                bail!("the address must not have a password: ssh asks for it")
            }
            Some((user, place)) => (Some(part(user, "user")?), place),
            None => (None, text),
        };
        let (name, port) = match place.strip_prefix('[') {
            Some(rest) => {
                let (address, port) = rest.split_once(']').context("the address has no ]")?;
                let address = address.parse::<Ipv6Addr>().context("this is not an IPv6 address")?;
                let port = match port.strip_prefix(':') {
                    None if !port.is_empty() => bail!("after ] comes only : and a port"),
                    port => port,
                };
                (address.to_string(), port)
            }
            None => {
                let (name, port) = match place.split_once(':') {
                    Some((name, port)) => (name, Some(port)),
                    None => (place, None),
                };
                (part(name, "computer")?, port)
            }
        };
        Ok(Some(Self { user, name, port: port.map(self::port).transpose()? }))
    }

    /// The argument of `ssh` for the user and the computer.
    #[cfg(any(unix, test))]
    pub fn target(&self) -> String {
        let user = self.user.as_ref().map(|user| format!("{user}@")).unwrap_or_default();
        format!("{user}{}", self.name)
    }
}

/// A name of a user or a computer.
fn part(text: &str, what: &str) -> Result<String> {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    if !text.starts_with(|c: char| c.is_ascii_alphanumeric()) || !text.bytes().all(is_plain) {
        bail!(
            "the name of the {what} can have only letters, digits, dots, - and _, and starts with a \
             letter or a digit. Give another name in ~/.ssh/config"
        );
    }
    Ok(text.to_owned())
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let is_v6 = self.name.contains(':');
        if let Some(user) = &self.user {
            write!(f, "{user}@")?;
        }
        if is_v6 {
            write!(f, "[{}]", self.name)?;
        } else {
            f.write_str(&self.name)?;
        }
        self.port.map_or(Ok(()), |port| write!(f, ":{port}"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_good_address_has_only_its_parts() {
        for (text, target, port) in [
            ("ssh://db", "db", None),
            ("SSH://anna@db.example.com:2222", "anna@db.example.com", Some(2222)),
            ("ssh://shop_db-1", "shop_db-1", None),
            ("ssh://10.0.0.5:22", "10.0.0.5", Some(22)),
            ("ssh://anna@[2001:DB8::1]:22", "anna@2001:db8::1", Some(22)),
            ("ssh://[::1]", "::1", None),
        ] {
            let host = Host::read(Path::new(text)).unwrap().unwrap();
            assert_eq!((host.target().as_str(), host.port), (target, port), "{text}");
            // What a person sees is the same address again.
            assert_eq!(Host::read(Path::new(&format!("ssh://{host}"))).unwrap().unwrap(), host);
        }
        for path in ["shop.lobster", "ssh", "ssh:shop", "./ssh://db", "/ssh://db", ""] {
            assert_eq!(Host::read(Path::new(path)).unwrap(), None, "{path}");
        }
    }

    #[test]
    fn nothing_can_become_an_option_or_a_command() {
        let long = "a".repeat(256);
        for wrong in [
            "",
            "-oProxyCommand=x",
            "-l@db",
            "anna@-oProxyCommand=x",
            "anna@",
            "@db",
            "a b",
            "a;b",
            "$(x)",
            "`x`",
            "a'b",
            "a\"b",
            "a\\b",
            "a\nb",
            "a\0b",
            "a%h",
            "a|b",
            "a&b",
            "a*b",
            "~a",
            ".a",
            "_a",
            "dätabase",
            "db\u{202e}",
            "anna:secret@db",
            ":x@db",
            "a@b@c",
            "db/shop",
            "db?x",
            "db#x",
            "db:",
            "db:0",
            "db:65536",
            "db:+22",
            "db:22x",
            "db:22:22",
            "::1",
            "[::1",
            "[::1]22",
            "[::1%eth0]",
            "[db]",
            "[]",
            "[::1]:",
            &long,
        ] {
            let error = Host::read(Path::new(&format!("ssh://{wrong}"))).unwrap_err();
            assert!(!format!("{error:#}").contains("secret"), "{wrong}");
        }
    }
}
