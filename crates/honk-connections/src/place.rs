//! Where a database is, how to get there, and the secrets for it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::google::Google;

/// The computer of `ssh` itself.
pub const LOCAL: &str = "127.0.0.1";
/// The servers on this computer that a key ring can have.
const HERE: [&str; 2] = ["unix:/", "https://127.0.0.1:"];
/// The start of each token of `honk serve`.
pub const TOKEN_START: &str = "hnk_";
/// The most bytes of a command for `ssh`.
pub const LONGEST_PROXY: usize = 1000;

/// Where a database is.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// The address for `ssh`, for example `anna@db.example.com`. With `login`, it can also be `unix:DIR` or
    /// `https://127.0.0.1:PORT`, a server on this computer.
    pub host: String,
    /// The port of the server, as the last computer sees it.
    pub port: u16,
    /// A file with the certificate of the server.
    pub cert: Option<PathBuf>,
    /// The user in the key ring, which then has the token and the certificate.
    pub login: Option<String>,
    /// Without it, `host` is the address for `ssh`, and the server is at that computer itself. Version 0.4.0 knows
    /// only these places.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<Net>,
}

/// The way to a server. `host` is then the name of the computer of the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Net {
    /// Without it, the app connects directly.
    pub ssh: Option<Ssh>,
    /// The SHA-256 of the certificate of the server from the last time.
    pub proof: Option<String>,
}

/// The computer that `ssh` connects to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// The address for `ssh`, for example `anna@db.example.com:2222`.
    pub host: String,
    /// The file with the private key. Without it, `ssh` tries the usual ones and the agent.
    pub key: Option<PathBuf>,
    /// How to reach a computer without a public address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// `ssh` reads its settings files, such as `~/.ssh/config`, where `host` can be a short name with another meaning.
    /// Only a person who wants this gets it. A place from before this field has `None`, see [`Place::has_settings`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<bool>,
}

/// A program that carries the bytes for `ssh`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proxy {
    /// The tunnel of Google Cloud.
    Google(Google),
    /// A program that `ssh` starts. It comes only from the field that the person fills in.
    Command(String),
}

impl Place {
    /// The program that carries the bytes for `ssh`.
    pub fn proxy(&self) -> Option<&Proxy> {
        self.net.as_ref()?.ssh.as_ref()?.proxy.as_ref()
    }

    /// Whether `ssh` reads its settings files. All places of version 0.4.0 need them. One with a tunnel has all that it
    /// needs.
    pub fn has_settings(&self) -> bool {
        let ssh = self.net.as_ref().and_then(|net| net.ssh.as_ref());
        ssh.is_none_or(|ssh| ssh.settings.unwrap_or(ssh.proxy.is_none()))
    }

    /// The computer of `ssh`, its key file, and the computer of the server as `ssh` sees it.
    pub fn way(&self) -> (Option<&str>, Option<&Path>, &str) {
        match &self.net {
            _ if self.is_here() => (None, None, &self.host),
            None => (Some(&self.host), None, LOCAL),
            Some(net) => {
                let ssh = net.ssh.as_ref();
                let key = ssh.and_then(|ssh| ssh.key.as_deref());
                (ssh.map(|ssh| ssh.host.as_str()), key, &self.host)
            }
        }
    }

    /// The SHA-256 of the certificate from the last time.
    pub fn proof(&self) -> Option<&str> {
        self.net.as_ref()?.proof.as_deref()
    }

    /// The same place with what the last connection found out.
    pub fn with_proof(mut self, proof: Option<String>) -> Self {
        if self.login.is_none() && self.proof() != proof.as_deref() {
            let (ssh, key, to) = self.way();
            let proxy = self.proxy().cloned();
            let settings = Some(self.has_settings());
            let ssh = ssh.map(|host| {
                let (host, key) = (host.into(), key.map(Into::into));
                Ssh { host, key, proxy, settings }
            });
            (self.host, self.net) = (to.to_owned(), Some(Net { ssh, proof }));
        }
        self.simplest()
    }

    /// Google proves who has the other end of its tunnel, so nobody has to compare the key of a new computer.
    pub fn proves_computer(&self) -> bool {
        matches!(self.proxy(), Some(Proxy::Google(_)))
    }

    /// The name under which `ssh` remembers the key of a machine of Google. Each project can have a machine with the same
    /// name, and none of the parts can have a `+`, so two machines never have the same one.
    pub fn alias(&self) -> Option<String> {
        let Some(Proxy::Google(google)) = self.proxy() else { return None };
        let name = self.way().0?.rsplit('@').next()?.split(':').next()?;
        Some(format!("google+{}+{}+{name}", google.project, google.zone))
    }

    /// The same computer of `ssh` with the user and the key that it accepted.
    pub fn with_login(mut self, user: &str, key: PathBuf) -> Self {
        if let Some(ssh) = self.net.as_mut().and_then(|net| net.ssh.as_mut()) {
            let computer = ssh.host.rsplit('@').next().unwrap_or_default();
            ssh.host = format!("{user}@{computer}");
            ssh.key = Some(key);
        }
        self
    }

    /// In the form of version 0.4.0, when it can say all of it.
    pub fn simplest(self) -> Self {
        // Version 0.4.0 always lets `ssh` read its settings.
        let is_old = self.proof().is_none() && self.has_settings();
        if is_old { self.old().unwrap_or(self) } else { self }
    }

    /// What version 0.4.0 can know about this place. It knows no key file and no direct connection, and `ssh` reads its
    /// settings there.
    pub fn old(&self) -> Option<Self> {
        if self.net.is_none() {
            return Some(self.clone());
        }
        match self.way() {
            (Some(ssh), None, LOCAL) if self.proxy().is_none() => {
                let (host, cert) = (ssh.to_owned(), self.cert.clone());
                Some(Self { host, port: self.port, cert, login: None, net: None })
            }
            _ => None,
        }
    }

    /// The computer that a person knows this database by.
    pub fn computer(&self) -> &str {
        match self.way() {
            (Some(ssh), _, LOCAL) => ssh,
            (.., to) => to,
        }
    }

    /// Its name alone, without the user and the port of `ssh`, for another program.
    pub fn host_name(&self) -> String {
        if self.is_here() { self.host.clone() } else { crate::origin::computer(self.computer()) }
    }

    /// Whether the server is on this computer, so nothing needs `ssh`.
    pub fn is_here(&self) -> bool {
        self.login.is_some() && HERE.iter().any(|scheme| self.host.starts_with(scheme))
    }

    /// The address as the program takes it.
    pub fn address(&self) -> String {
        match self.way() {
            _ if self.is_here() => self.host.clone(),
            (Some(ssh), ..) => format!("ssh://{ssh}"),
            (None, _, to) => format!("tcp://{to}"),
        }
    }

    /// For a person.
    pub fn shown(&self) -> String {
        let place = match self.is_here() {
            true => self.host.clone(),
            false => match self.way() {
                (Some(ssh), _, to) if to != LOCAL => {
                    format!("{to}, port {}, through {ssh}", self.port)
                }
                _ => format!("{}, port {}", self.computer(), self.port),
            },
        };
        match &self.login {
            Some(login) => format!("{place}, as {login}"),
            None => place,
        }
    }
}

/// What only the person has. It is never in an argument or an error, and the app keeps it only in
/// [`crate::vault::Vault`].
#[derive(Clone)]
pub struct Secrets {
    /// The token of `honk serve`.
    pub token: Zeroizing<String>,
    /// The password for `ssh`, or the passphrase of the key file. Empty when `ssh` needs none.
    pub ssh: Zeroizing<String>,
}

/// Whether a text has a token of `honk serve` in it, also only the start of one.
pub fn is_token(text: &str) -> bool {
    text.contains(TOKEN_START)
}

/// Whether `ssh` can get this text as an address and not as an option.
pub fn is_address(host: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "@.-_:[]".contains(c);
    !host.is_empty() && !host.starts_with('-') && host.chars().all(is_plain)
}

/// Whether `ssh` can get this text as one command.
pub fn is_proxy(proxy: &Proxy) -> bool {
    match proxy {
        Proxy::Google(google) => google.is_possible(),
        Proxy::Command(text) => {
            !text.is_empty()
                && text.len() <= LONGEST_PROXY
                && !text.contains(char::is_control)
                && !is_token(text)
        }
    }
}

/// Characters that need no escape in a line. The text has its full size from the start.
pub fn hex(bytes: &[u8]) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(2 * bytes.len()));
    for byte in bytes {
        for digit in [byte >> 4, byte & 15] {
            text.push(char::from(b"0123456789abcdef"[usize::from(digit)]));
        }
    }
    text
}

/// The text of [`hex`]. `None` when it is another one.
pub fn unhex(text: &str) -> Option<Zeroizing<String>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(text.len() / 2));
    for at in (0..text.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&text[at..at + 2], 16).ok()?);
    }
    std::str::from_utf8(&bytes).ok().map(|text| Zeroizing::new(text.to_owned()))
}
