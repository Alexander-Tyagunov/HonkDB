//! What a person writes about a connection, and the place that it means.
//!
//! The desktop app and the start page have the same fields, so both take the same texts and give the same answers.

use std::net::Ipv6Addr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::google::Google;
use crate::place::{LOCAL, Net, Place, Proxy, Ssh, TOKEN_START, is_address, is_proxy, is_token};

/// The port of `honk serve`.
pub const PORT: u16 = 7600;
/// The port of `ssh`.
pub const SSH_PORT: u16 = 22;

/// All but the secrets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    /// The computer of the database. It can be empty with `ssh`.
    pub host: String,
    /// The port of the database.
    pub port: String,
    /// Without it, the connection is direct.
    pub ssh: Option<SshFields>,
}

/// The part for `ssh`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshFields {
    /// The computer of `ssh`. A person can write the user and the port here too.
    pub host: String,
    /// The port of `ssh`.
    pub port: String,
    /// The user at that computer. It can be empty.
    pub user: String,
    /// The file with the private key.
    pub key: Option<PathBuf>,
    /// How to reach a computer without a public address.
    pub proxy: Option<Proxy>,
    /// `ssh` reads its settings files, so the host can be a short name from there.
    pub settings: bool,
}

impl Fields {
    /// The fields of a place that the person saved.
    pub fn of(place: &Place) -> Self {
        let (ssh, key, to) = place.way();
        // The computer of `ssh` itself needs no second name.
        let host = if ssh.is_some() && to == LOCAL { "" } else { to };
        let ssh = ssh.map(|ssh| {
            let Parts { user, host, port } = Parts::of(ssh);
            SshFields {
                host,
                port,
                user,
                key: key.map(Into::into),
                proxy: place.proxy().cloned(),
                settings: place.has_settings(),
            }
        });
        Self { host: host.to_owned(), port: place.port.to_string(), ssh }
    }

    /// The place that the person means. `old` is the one from before, whose server can have shown its certificate, and
    /// `cert` a file with a certificate. The program checks the address again, before `ssh` gets it.
    pub fn place(&self, old: Option<&Place>, cert: Option<PathBuf>) -> Result<Place, &'static str> {
        let ssh = self.ssh.as_ref();
        // The app or `ssh` would ask the network for a computer with this name.
        if is_token(&self.host) || ssh.is_some_and(|ssh| is_token(&ssh.host) || is_token(&ssh.user))
        {
            return Err(
                "The text of the host is a token. Paste it under Token, and write the address of the computer, for \
                 example db.example.com.",
            );
        }
        let host = self.host.trim();
        let host = ["ssh://", "https://", "http://", "tcp://"]
            .iter()
            .find_map(|scheme| host.strip_prefix(scheme))
            .unwrap_or(host)
            .trim_end_matches('/');
        if host.contains('@') {
            return Err(
                "The host of the database has no user. For an address like anna@db.example.com, select Connect \
                 through SSH and write it there.",
            );
        }
        let is_v6 = host.trim_matches(['[', ']']).parse::<Ipv6Addr>().is_ok();
        let host = if is_v6 { host.trim_matches(['[', ']']) } else { host };
        if !is_v6 && host.contains(':') {
            return Err("Write the port of the database under Port.");
        }
        let host = match host {
            "" | "localhost" if ssh.is_some() => LOCAL,
            // Many people write the computer of `ssh` in both fields.
            host if ssh.is_some_and(|ssh| Parts::of(ssh.host.trim()).host == host) => LOCAL,
            "" => return Err("Write the host of the database, for example db.example.com."),
            host if is_address(host) => host,
            _ => return Err("Write the host as a name or an address, for example db.example.com."),
        };
        let port = port(&self.port).ok_or("The port is a number from 1 to 65535.")?;
        let ssh = ssh.map(SshFields::ssh).transpose()?;
        let net = Some(Net { ssh, proof: None });
        let place = Place { host: host.to_owned(), port, cert, login: None, net };
        // The certificate belongs to this server only.
        let old = old.filter(|old| {
            old.way().0 == place.way().0 && old.way().2 == place.way().2 && old.port == port
        });
        let proof = old.and_then(Place::proof).map(str::to_owned);
        Ok(place.with_proof(proof))
    }
}

impl SshFields {
    fn ssh(&self) -> Result<Ssh, &'static str> {
        const WRONG: &str =
            "Write the SSH host as a name or an address, for example server.example.com.";
        let text = self.host.trim();
        let text = text.strip_prefix("ssh://").unwrap_or(text).trim_end_matches('/');
        // A person can also write all in one field, as for the program `ssh`.
        let mut parts = Parts::of(text);
        if !self.user.trim().is_empty() && parts.user.is_empty() {
            self.user.trim().clone_into(&mut parts.user);
        }
        if parts.port == SSH_PORT.to_string() {
            self.port.trim().clone_into(&mut parts.port);
        }
        let port = port(&parts.port).ok_or("The port of SSH is a number from 1 to 65535.")?;
        if parts.host.is_empty() {
            return Err(WRONG);
        }
        let mut host =
            if parts.host.contains(':') { format!("[{}]", parts.host) } else { parts.host };
        if !parts.user.is_empty() {
            host = format!("{}@{host}", parts.user);
        }
        // Without a port, `ssh` takes the one of its own settings, or 22.
        if port != SSH_PORT {
            host = format!("{host}:{port}");
        }
        if !is_address(&host) {
            return Err(WRONG);
        }
        let proxy = self.proxy.as_ref().map(|proxy| match proxy {
            Proxy::Google(Google { project, zone }) => {
                let (project, zone) = (project.trim().to_owned(), zone.trim().to_owned());
                Proxy::Google(Google { project, zone })
            }
            Proxy::Command(command) => Proxy::Command(command.trim().to_owned()),
        });
        match &proxy {
            Some(proxy @ Proxy::Google(_)) if !is_proxy(proxy) => {
                Err("Write the ID of the Google Cloud project, and the zone of the machine.")
            }
            Some(proxy) if !is_proxy(proxy) => {
                Err("Write the command in one line, and without a token.")
            }
            _ => Ok(Ssh { host, key: self.key.clone(), proxy, settings: Some(self.settings) }),
        }
    }
}

/// `anna@db.example.com:2222` in its parts.
struct Parts {
    user: String,
    host: String,
    port: String,
}

impl Parts {
    fn of(text: &str) -> Self {
        let (user, rest) = text.rsplit_once('@').unwrap_or(("", text));
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port),
            _ => (rest, "22"),
        };
        let host = host.trim_matches(['[', ']']);
        Self { user: user.into(), host: host.into(), port: port.into() }
    }
}

fn port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|port| *port > 0)
}

/// The token of a text, which can have other words around it.
pub fn token_in(text: &str) -> Option<Zeroizing<String>> {
    let is_good = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let token = match text.find(TOKEN_START) {
        Some(at) => text[at..].split(|c| !is_good(c)).next().unwrap_or_default(),
        None => text.trim(),
    };
    (!token.is_empty()).then(|| Zeroizing::new(token.to_owned()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn fields(host: &str, ssh: Option<(&str, &str, &str)>) -> Fields {
        let ssh = ssh.map(|(user, host, port)| SshFields {
            host: host.into(),
            port: port.into(),
            user: user.into(),
            key: None,
            proxy: None,
            settings: false,
        });
        Fields { host: host.into(), port: "7600".into(), ssh }
    }

    fn place(host: &str, ssh: Option<(&str, &str, &str)>) -> Result<Place, &'static str> {
        fields(host, ssh).place(None, None)
    }

    /// Each place goes into the fields and comes back as it was.
    #[test]
    fn the_fields_keep_a_place() {
        let key = Some(PathBuf::from("/home/anna/.ssh/id"));
        for (ssh, host) in [
            (None, "db.example.com"),
            (None, "::1"),
            (Some("anna@db.example.com"), LOCAL),
            (Some("db"), LOCAL),
            (Some("anna@db.example.com:2222"), "10.0.0.7"),
            (Some("anna@[::1]:2222"), LOCAL),
            (Some("[fe80::1]"), LOCAL),
        ] {
            let google = Google { project: "shop".into(), zone: "us-central1-a".into() };
            let command = Some(Proxy::Command("nc -X 5 %h %p".into()));
            for (key, proof, proxy) in [
                (None, None, None),
                (key.clone(), Some("a".repeat(64)), None),
                (None, None, Some(Proxy::Google(google))),
                (None, None, command),
            ] {
                let ssh = ssh.map(|ssh| Ssh {
                    host: ssh.into(),
                    key: key.clone(),
                    proxy: proxy.clone(),
                    settings: Some(key.is_some()),
                });
                let net = Some(Net { ssh, proof });
                let place = Place { host: host.into(), port: 7601, cert: None, login: None, net };
                let place = place.simplest();
                let back = Fields::of(&place).place(Some(&place), None).unwrap();
                let text = |place| serde_json::to_string(place).unwrap();
                assert_eq!(text(&back), text(&place));
            }
        }
    }

    #[test]
    fn a_person_writes_an_address_in_many_ways() {
        let ssh = |user, host, port| place("", Some((user, host, port))).unwrap();
        for place in [
            ssh("anna", "db.example.com", "2222"),
            ssh("", "anna@db.example.com:2222", "22"),
            ssh("", " ssh://anna@db.example.com:2222/ ", "22"),
            ssh("", "anna@db.example.com", "2222"),
        ] {
            assert_eq!(place.way().0, Some("anna@db.example.com:2222"));
            assert!(place.old().is_some(), "0.4.0 can read it");
            assert!(!place.has_settings(), "only the form counts");
        }
        let direct = place("https://db.example.com/", None).unwrap();
        assert_eq!(direct.address(), "tcp://db.example.com");
        let token = token_in("export TOKEN=\"hnk_a_b1\" # mine").unwrap();
        assert_eq!(token.as_str(), "hnk_a_b1");
        assert!(token_in(" ").is_none());
        for (host, ssh) in [
            ("", None),
            ("anna@db", None),
            ("db:7600", None),
            ("-oProxyCommand=x", None),
            ("hnk_secret", None),
            ("", Some(("", "", "22"))),
            ("", Some(("", "-oProxyCommand=x", "22"))),
            ("", Some(("", "db", "0"))),
            ("", Some(("a b", "db", "22"))),
            ("", Some(("", "hnk_secret", "22"))),
        ] {
            assert!(place(host, ssh).is_err(), "{host} {ssh:?}");
        }
    }

    /// Another server must not get the trust of the one from before.
    #[test]
    fn a_new_host_starts_without_the_old_certificate() {
        let net = Some(Net { ssh: None, proof: Some("a".repeat(64)) });
        let old = Place { host: "a.example".into(), port: 7600, cert: None, login: None, net };
        assert!(fields("a.example", None).place(Some(&old), None).unwrap().proof().is_some());
        assert!(fields("b.example", None).place(Some(&old), None).unwrap().proof().is_none());
    }
}
