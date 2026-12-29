//! The tokens and passwords of the saved connections, so that a person gives them one time.
//!
//! | System | Where they are |
//! | --- | --- |
//! | macOS | the login keychain, through the program `security` of the system |
//! | Windows | the Credential Manager |
//! | Linux | the Secret Service, for example of the GNOME Keyring or of KDE Wallet |
//! | Linux without this service | the file `credentials.json`, which only this user can read. It has no encryption |
//!
//! One entry has all secrets of one connection. Its name is the address, see [`id`]. The list of the databases never
//! has a secret.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::cloud::{Place, Secrets, hex};

#[cfg(any(test, target_os = "linux"))]
mod file;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use mac as system;
#[cfg(windows)]
use windows as system;

const SERVICE: &str = "HonkDB";

/// All copies are the same one.
#[derive(Clone, Default)]
pub enum Vault {
    #[default]
    System,
    /// The tests must not change the keychain of a person.
    #[cfg(test)]
    File(std::path::PathBuf),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content<'t> {
    token: &'t str,
    /// As hexadecimal digits, so that no character needs an escape.
    ssh: &'t str,
}

impl Vault {
    /// `None` when nothing is saved for this connection.
    pub fn read(&self, place: &Place) -> Result<Option<Secrets>, String> {
        let Some(id) = id(place) else { return Ok(None) };
        let text = match self {
            Self::System => system::read(&id),
            #[cfg(test)]
            Self::File(path) => file::read(path, &id),
        };
        let text = text.map_err(|error| format!("The app cannot read the saved token: {error}."));
        // A damaged entry is the same as no entry: the person gives the token again.
        Ok(text?.and_then(|text| decode(&text)))
    }

    pub fn save(&self, place: &Place, secrets: &Secrets) -> Result<(), String> {
        let Some(id) = id(place) else { return Ok(()) };
        let text = encode(secrets)?;
        let saved = match self {
            Self::System => system::save(&id, &text),
            #[cfg(test)]
            Self::File(path) => file::save(path, &id, &text),
        };
        saved.map_err(|error| format!("The app cannot save the token: {error}."))
    }

    pub fn remove(&self, place: &Place) -> Result<(), String> {
        let Some(id) = id(place) else { return Ok(()) };
        let removed = match self {
            Self::System => system::remove(&id),
            #[cfg(test)]
            Self::File(path) => file::remove(path, &id),
        };
        removed.map_err(|error| format!("The app cannot remove the saved token: {error}."))
    }
}

/// The name of the entry. Two connections have the same one only when they are the same database, see
/// [`crate::known::Known::key`]. `None` for the key ring, which has its own secrets.
fn id(place: &Place) -> Option<String> {
    if place.login.is_some() {
        return None;
    }
    let (ssh, _, to) = place.way();
    Some(match ssh {
        Some(ssh) => format!("ssh://{ssh}/{to}/{}", place.port),
        None => format!("tcp://{to}/{}", place.port),
    })
}

/// Hexadecimal digits, which no store and no command line changes.
fn encode(secrets: &Secrets) -> Result<Zeroizing<String>, String> {
    let content = Content { token: &secrets.token, ssh: &hex(secrets.ssh.as_bytes()) };
    let text = serde_json::to_string(&content).map_err(|error| error.to_string())?;
    Ok(hex(Zeroizing::new(text).as_bytes()))
}

fn decode(text: &str) -> Option<Secrets> {
    let text = unhex(text.trim())?;
    let content: Content<'_> = serde_json::from_str(&text).ok()?;
    Some(Secrets { token: Zeroizing::new(content.token.to_owned()), ssh: unhex(content.ssh)? })
}

fn unhex(text: &str) -> Option<Zeroizing<String>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(text.len() / 2));
    for at in (0..text.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&text[at..at + 2], 16).ok()?);
    }
    std::str::from_utf8(&bytes).ok().map(|text| Zeroizing::new(text.to_owned()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::cloud::{LOCAL, Net, Ssh};
    use crate::test_dir::TestDir;

    fn place(ssh: Option<&str>, host: &str) -> Place {
        let ssh = ssh.map(|host| Ssh { host: host.into(), key: None, proxy: None });
        let net = Some(Net { ssh, proof: None });
        Place { host: host.into(), port: 7600, cert: None, login: None, net }
    }

    fn secrets(token: &str, ssh: &str) -> Secrets {
        Secrets { token: token.to_owned().into(), ssh: ssh.to_owned().into() }
    }

    #[test]
    fn each_connection_has_its_own_secrets() {
        let dir = TestDir::new("app-vault");
        let vault = Vault::File(dir.join("app/credentials.json"));
        let all = [
            place(None, "a.example"),
            place(None, "b.example"),
            place(Some("anna@a.example"), LOCAL),
            place(Some("anna@a.example"), "b.example"),
        ];
        for (n, place) in all.iter().enumerate() {
            assert!(vault.read(place).unwrap().is_none());
            vault.save(place, &secrets(&format!("hnk_{n}"), "a \"\\ü\n")).unwrap();
        }
        vault.save(&all[1], &secrets("hnk_new", "")).unwrap();
        vault.remove(&all[2]).unwrap();
        vault.remove(&all[2]).unwrap();
        let read =
            |place| vault.read(place).unwrap().map(|s| (s.token.to_string(), s.ssh.to_string()));
        let first = |n: &str| Some((format!("hnk_{n}"), "a \"\\ü\n".to_owned()));
        let new = Some(("hnk_new".to_owned(), String::new()));
        assert_eq!(all.each_ref().map(read), [first("0"), new, None, first("3")]);
        // The form of 0.4.0 is the same connection.
        vault.save(&all[2].old().unwrap(), &secrets("hnk_old", "")).unwrap();
        assert_eq!(read(&all[2]).unwrap().0, "hnk_old");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = std::fs::metadata(dir.join("app/credentials.json")).unwrap().permissions();
            assert_eq!(rights.mode() & 0o777, 0o600);
        }
    }

    /// `cargo test -p honk-app the_store_of_this_system -- --ignored`
    #[test]
    #[ignore = "it changes the store of the system"]
    fn the_store_of_this_system_keeps_a_secret() {
        let place = place(Some("nobody@test.invalid"), "test \"honk\" $(x).invalid");
        let vault = Vault::System;
        vault.remove(&place).unwrap();
        assert!(vault.read(&place).unwrap().is_none());
        for token in ["hnk_one".to_owned(), "hnk_two".to_owned(), "x".repeat(256)] {
            vault.save(&place, &secrets(&token, "pass ü \"word\"")).unwrap();
            let read = vault.read(&place).unwrap().unwrap();
            assert_eq!(
                (read.token.as_str(), read.ssh.as_str()),
                (token.as_str(), "pass ü \"word\"")
            );
        }
        vault.remove(&place).unwrap();
        assert!(vault.read(&place).unwrap().is_none());
    }
}
