//! The connections that the person saved in the desktop app, on the start page or with `honk connection`. All of them
//! have one list and one store for the secrets, see [`honk_connections`].

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use honk_connections::label::Label;
use honk_connections::{Known, List, Place, Proxy, Vault};
use zeroize::Zeroizing;

use super::address::Address;
use super::asks::is_for_key;
use super::client::Secret;
use super::host::Host;
use super::link::name;
use super::reach::{Reached, To, Unknown, reach};
use super::{Place as Remote, RemoteArgs};
use crate::field;
use crate::term::one_line;
use crate::web::secret::ServerToken;

/// So many questions can come before a connection: about the computer, the certificate and two passwords.
const MOST_QUESTIONS: usize = 5;

/// One entry of the list.
pub struct Entry {
    pub name: String,
    pub known: Known,
}

/// All connections, with the names that the person sees.
pub fn all(list: &List) -> Result<Vec<Entry>> {
    let error = |text: String| anyhow!(text);
    let labels = list.labels().read().unwrap_or_default();
    let entry = |known: Known| {
        let label = labels.get(&known.key()).map(|label: &Label| label.name.clone());
        let name = label.filter(|name| !name.is_empty()).unwrap_or_else(|| match &known {
            Known::File(path) => {
                path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
            }
            // Another program can read the name, and the user of `ssh` is not its business.
            Known::Cloud(place) => place.host_name(),
        });
        Entry { name, known }
    };
    Ok(list.read().map_err(error)?.into_iter().map(entry).collect())
}

pub fn find(list: &List, name: &str) -> Result<Known> {
    // The lists of the app and of the web interface show a connection without a name with its user.
    let is_it = |entry: &Entry| {
        entry.name == name
            || matches!(&entry.known, Known::Cloud(place) if place.computer() == name)
    };
    let mut found = all(list)?.into_iter().filter(is_it);
    let entry = found.next();
    let entry = entry.with_context(|| {
        format!("there is no saved connection {name}. To see all: honk connection list")
    })?;
    ensure!(
        found.next().is_none(),
        "more than one connection has the name {name}. Give one of them another name in the desktop app"
    );
    Ok(entry.known)
}

/// The place for a command. A server of the key ring gets its usual address.
pub fn place(name: &str) -> Result<Remote> {
    match find(&List::of_user(), name)? {
        Known::File(path) => {
            bail!("{name} is a file on this computer. Use its path: {}", path.display())
        }
        Known::Cloud(place) if place.login.is_some() => {
            let port = (!place.is_here()).then_some(place.port);
            let options = RemoteArgs::of(place.login.clone(), place.cert.clone(), port);
            let place = options.place(Path::new(&place.address()))?;
            place.context("this is not an address of a server")
        }
        Known::Cloud(place) => Ok(Remote {
            address: Address::Saved(name.to_owned()),
            port: place.port,
            token_file: None,
            server_cert: None,
            login: None,
            signs: false,
        }),
    }
}

/// Connects with the saved secrets, and asks for one that is not there. It keeps what it learned about the server.
pub fn open(name: &str, secret: Secret) -> Result<(Reached, ServerToken)> {
    let (list, error) = (List::of_user(), |text: String| anyhow!(text));
    let Known::Cloud(place) = find(&list, name)? else { bail!("{name} is not a server") };
    let saved = Vault::default().read(&place, &list).map_err(error)?;
    let (token, ssh) = saved.map(|saved| (saved.token, saved.ssh)).unzip();
    let mut way = WayThere { place, trusted: None, ssh: ssh.unwrap_or_default(), secret };
    let reached = way.go(reach)?;
    let token = match token {
        Some(token) => token,
        None => secret(&format!("Token for {name}"), "Save it with honk connection add")?,
    };
    let token = ServerToken::new(token).context("this is not a token of honk serve")?;
    let place = way.place.clone().with_proof(reached.known.clone());
    if place.proof() != way.place.proof() || way.has_answer() {
        list.add(&Known::Cloud(place)).map_err(error)?;
    }
    Ok((reached, token))
}

/// A connection with a person at the terminal, who answers its questions.
pub struct WayThere {
    pub place: Place,
    /// The fingerprint of a new computer that the person accepted.
    pub trusted: Option<String>,
    /// The password or the passphrase for `ssh`.
    pub ssh: Zeroizing<String>,
    pub secret: Secret,
}

impl WayThere {
    fn has_answer(&self) -> bool {
        self.trusted.is_some()
    }

    /// Does the work again after each answer of the person.
    pub fn go<T>(&mut self, work: impl Fn(&To, Zeroizing<String>) -> Result<T>) -> Result<T> {
        for _ in 0..MOST_QUESTIONS {
            let to = to(self.place.clone(), self.trusted.clone())?;
            let error = match work(&to, self.ssh.clone()) {
                Ok(done) => return Ok(done),
                Err(error) => error,
            };
            match error.downcast_ref::<Unknown>() {
                Some(Unknown::Computer { fingerprint, .. }) => {
                    trust(
                        "This is the first SSH connection to this computer. Compare its fingerprint with the one of \
                         your server",
                        fingerprint,
                    )?;
                    self.trusted = Some(fingerprint.clone());
                }
                Some(Unknown::Server { fingerprint, is_changed }) => {
                    let text = if *is_changed {
                        "The server has ANOTHER certificate than before. Somebody can be between you and the \
                         database. Its fingerprint is now"
                    } else {
                        "No public authority proves the certificate of this server. Compare its fingerprint with the \
                         one of your server"
                    };
                    trust(text, fingerprint)?;
                    self.place = self.place.clone().with_proof(Some(fingerprint.clone()));
                }
                Some(Unknown::Secret { question, key }) => {
                    self.ssh = (self.secret)(
                        &shown(question, key.as_deref()),
                        "Save it with honk connection add",
                    )?;
                }
                None => return Err(error),
            }
        }
        bail!("there is no connection after {MOST_QUESTIONS} answers")
    }
}

/// The other computer can write a question, so the person sees who asks, and no control characters.
fn shown(question: &str, key: Option<&str>) -> String {
    let text = one_line(question);
    match key {
        _ if is_for_key(question) => text,
        Some(key) => format!(
            "The private key {} has a passphrase, which you can write here too. The server asks: {text}",
            one_line(key)
        ),
        None => format!("The server asks: {text}"),
    }
}

fn trust(text: &str, fingerprint: &str) -> Result<()> {
    eprintln!("{text}:");
    let other = "Connect one time in the desktop app or at a terminal";
    ensure!(field::ask(fingerprint, "Trust it and connect?", other)?, "you did not trust it");
    Ok(())
}

/// How to reach the server of a place. `trusted` is the fingerprint of a new computer that the person accepted.
pub fn to(place: Place, trusted: Option<String>) -> Result<To> {
    let known = Known::Cloud(place);
    ensure!(known.is_possible(), "this address is not possible");
    let Known::Cloud(place) = known else { unreachable!("it is a server") };
    ensure!(place.login.is_none(), "this server is in the key ring");
    let (ssh, key, host) = place.way();
    let read = |host: &str| -> Result<Host> {
        Host::read(Path::new(&format!("ssh://{host}")))?.context("this is not an address of ssh")
    };
    let settings = place.has_settings();
    let proxy = match place.proxy() {
        Some(Proxy::Google(google)) => Some(google.command().map_err(|error| anyhow!(error))?),
        Some(Proxy::Command(command)) => Some(command.clone()),
        None => None,
    };
    Ok(To {
        ssh: ssh.map(read).transpose()?,
        host: name(host)?,
        port: place.port,
        key: key.map(Into::into),
        proxy,
        alias: place.alias(),
        // Google proves who has the other end of its tunnel.
        takes_new: place.proves_computer(),
        settings,
        known: place.proof().map(str::to_owned),
        trusted,
        cert: place.cert.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_of_the_server_shows_who_asks_and_has_no_control_characters() {
        assert_eq!(shown("(anna@db) Code: ", None), "The server asks: (anna@db) Code: ");
        let text = shown("a\u{1b}[2Jb\nc\u{202e}", None);
        assert!(text.starts_with("The server asks: a"));
        assert!(!text.contains(crate::term::is_hidden), "{text}");
        // This file is not here, so another computer wrote the text.
        assert!(
            shown("Enter passphrase for key '/not/here': ", None).starts_with("The server asks: ")
        );
        assert!(
            shown("Password:", Some("/home/anna/id")).contains("/home/anna/id has a passphrase")
        );
    }
}
