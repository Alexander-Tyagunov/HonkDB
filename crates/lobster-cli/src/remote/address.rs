//! The address of a server in the place of a database file.
//!
//! | Address | Server |
//! | --- | --- |
//! | `ssh://HOST` | on another computer, see [`super::host`] |
//! | `unix:DIR` | on this computer, at the socket that `lobster serve --socket DIR` makes |
//! | `http://127.0.0.1:PORT` | on this computer, without TLS |
//! | `https://127.0.0.1:PORT` | on this computer, with TLS and one exact certificate |
//!
//! At a socket, the system proves that the server runs as the same user. At a port without TLS, nothing
//! proves the server. Without TLS, the token would be readable in a network. So `http://` never leaves this computer.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::PORT;
use super::host::{self, Host, starts_with};

const UNIX: &str = "unix:";
const HTTP: &str = "http://";
const HTTPS: &str = "https://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Ssh(Host),
    /// The folder with the socket.
    Socket(PathBuf),
    Here(Here),
}

/// A port of this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Here {
    pub port: u16,
    pub has_tls: bool,
}

/// Also for an address with an error, which must not become the name of a file.
pub fn is_remote(db: &Path) -> bool {
    host::is_ssh(db) || [UNIX, HTTP, HTTPS].iter().any(|scheme| starts_with(db, scheme))
}

impl Address {
    /// `None` is a path. No error repeats the text, because it can have a password.
    pub fn read(db: &Path) -> Result<Option<Self>> {
        if let Some(host) = Host::read(db)? {
            return Ok(Some(Self::Ssh(host)));
        }
        if starts_with(db, UNIX) {
            let folder = db.to_str().and_then(|text| text.get(UNIX.len()..));
            let folder = folder.context("the path of the folder is not UTF-8")?;
            if folder.is_empty() || folder.starts_with("//") {
                bail!("write unix:DIR, with the folder of lobster serve --socket DIR");
            }
            return Ok(Some(Self::Socket(folder.into())));
        }
        let has_tls = starts_with(db, HTTPS);
        if !has_tls && !starts_with(db, HTTP) {
            return Ok(None);
        }
        let scheme = if has_tls { HTTPS } else { HTTP };
        let text = db.to_str().and_then(|text| text.get(scheme.len()..));
        let text = text.context("the address has a character that is not possible in it")?;
        let text = text.strip_suffix('/').unwrap_or(text);
        if text.contains('@') {
            bail!("the address must not have a user or a password. The command asks for a token");
        }
        if text.contains(['/', '?', '#']) {
            bail!(
                "write only {scheme}127.0.0.1:PORT. The server has one database, so there is no path"
            );
        }
        let (name, port) = match text.split_once(':') {
            Some((name, port)) => (name, host::port(port)?),
            None => (text, PORT),
        };
        if name != "127.0.0.1" && !name.eq_ignore_ascii_case("localhost") {
            bail!(
                "{scheme} works only with 127.0.0.1, a server on this computer. For another computer, \
                 use ssh://HOST"
            );
        }
        Ok(Some(Self::Here(Here { port, has_tls })))
    }
}

impl Address {
    /// A short name for the prompt of the shell.
    pub fn name(&self) -> String {
        match self {
            Self::Ssh(host) => host.to_string(),
            Self::Socket(folder) => folder.display().to_string(),
            Self::Here(here) => format!("127.0.0.1:{}", here.port),
        }
    }
}

/// As a person can write it in a command.
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ssh(host) => write!(f, "ssh://{host}"),
            Self::Socket(folder) => write!(f, "{UNIX}{}", folder.display()),
            Self::Here(Here { port, has_tls }) => {
                write!(f, "{}127.0.0.1:{port}", if *has_tls { HTTPS } else { HTTP })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn an_address_of_this_computer_is_the_same_in_each_form() {
        for (text, same) in [
            ("http://127.0.0.1", "http://127.0.0.1:7600"),
            ("HTTP://LOCALHOST:7601/", "http://127.0.0.1:7601"),
            ("https://localhost", "https://127.0.0.1:7600"),
            ("ssh://anna@db:22", "ssh://anna@db:22"),
            ("unix:/run/shop", "unix:/run/shop"),
            ("Unix:run", "unix:run"),
        ] {
            let address = Address::read(Path::new(text)).unwrap().unwrap();
            assert_eq!(address.to_string(), same, "{text}");
        }
        for wrong in ["unix:", "unix:///run/shop"] {
            assert!(Address::read(Path::new(wrong)).is_err(), "{wrong}");
        }
        for path in ["shop.lobster", "unix", "http", "http:/x", "./http://127.0.0.1", ""] {
            assert!(!is_remote(Path::new(path)), "{path}");
            assert_eq!(Address::read(Path::new(path)).unwrap(), None, "{path}");
        }
    }

    /// The token must not go to a network without a check.
    #[test]
    fn no_other_computer_gets_a_token() {
        for wrong in [
            "",
            "db.example.com",
            "10.0.0.5:7600",
            "0.0.0.0",
            "127.0.0.2",
            "127.1",
            "2130706433",
            "[::1]:7600",
            "localhost.example.com",
            "127.0.0.1.example.com",
            "127.0.0.1@db.example.com",
            "anna:secret@127.0.0.1",
            "127.0.0.1:7600@db",
            "127.0.0.1:",
            "127.0.0.1:0",
            "127.0.0.1:+1",
            "127.0.0.1:65536",
            "127.0.0.1/shop",
            "127.0.0.1?x",
            "127.0.0.1#x",
            " 127.0.0.1",
            "127.0.0.1\n",
        ] {
            for scheme in [HTTP, HTTPS] {
                let text = format!("{scheme}{wrong}");
                assert!(is_remote(Path::new(&text)), "{text}");
                let error = Address::read(Path::new(&text)).unwrap_err();
                assert!(!format!("{error:#}").contains("secret"), "{text}");
            }
        }
    }
}
