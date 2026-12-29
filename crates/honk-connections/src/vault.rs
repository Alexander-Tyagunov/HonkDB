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

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::google::Google;
use crate::known::{Known, List};
use crate::place::{Place, Proxy, Secrets, hex, unhex};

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
    /// The store of the system, see above.
    #[default]
    System,
    /// Only for tests, which must not change the keychain of a person.
    File(PathBuf),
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
    pub fn read(&self, place: &Place, list: &List) -> Result<Option<Secrets>, String> {
        let Some(id) = id(place) else { return Ok(None) };
        let mut text = self.text(&id)?;
        if text.is_none()
            && let Some(old) = old_id(place, list)
        {
            text = self.text(&old)?;
        }
        // A damaged entry is the same as no entry: the person gives the token again.
        Ok(text.and_then(|text| decode(&text)))
    }

    fn text(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let text = match self {
            Self::System => system::read(id),
            Self::File(path) => file::read(path, id),
        };
        text.map_err(|error| format!("The app cannot read the saved token: {error}."))
    }

    /// The file with the secrets, when this system has no store for them. The person must know about it.
    pub fn plain_file(&self) -> Option<PathBuf> {
        match self {
            #[cfg(target_os = "linux")]
            Self::System => system::plain_file(),
            #[cfg(not(target_os = "linux"))]
            Self::System => None,
            Self::File(_) => None,
        }
    }

    /// What the person must know before [`Self::save`].
    pub fn note(&self) -> Option<String> {
        self.plain_file().map(|path| {
            format!(
                "This computer has no store for passwords, such as GNOME Keyring or KDE Wallet. So it saves them in {}, \
                 without encryption. Only your account can read this file.",
                path.display()
            )
        })
    }

    /// Keeps the secrets of a connection, in the place of the ones from before.
    pub fn save(&self, place: &Place, secrets: &Secrets) -> Result<(), String> {
        let Some(id) = id(place) else { return Ok(()) };
        let text = encode(secrets)?;
        let saved = match self {
            Self::System => system::save(&id, &text),
            Self::File(path) => file::save(path, &id, &text),
        };
        saved.map_err(|error| format!("The app cannot save the token: {error}."))
    }

    /// Forgets the secrets of a connection.
    pub fn remove(&self, place: &Place, list: &List) -> Result<(), String> {
        for id in id(place).into_iter().chain(old_id(place, list)) {
            let removed = match self {
                Self::System => system::remove(&id),
                Self::File(path) => file::remove(path, &id),
            };
            removed.map_err(|error| format!("The app cannot remove the saved token: {error}."))?;
        }
        Ok(())
    }
}

/// The name of the entry. Two connections have the same one only when they are the same database, see
/// [`crate::known::Known::key`]. `None` for the key ring, which has its own secrets.
fn id(place: &Place) -> Option<String> {
    if place.login.is_some() {
        return None;
    }
    let direct = direct_id(place);
    Some(match place.proxy() {
        None => direct,
        // No name has a `/`, see [`crate::google::Google::is_possible`].
        Some(Proxy::Google(Google { project, zone })) => {
            format!("google://{project}/{zone}/{direct}")
        }
        Some(Proxy::Command(text)) => {
            format!("command://{}/{direct}", honk_core::sha256_text(text.as_bytes()))
        }
    })
}

/// The name without the tunnel.
fn direct_id(place: &Place) -> String {
    let (ssh, _, to) = place.way();
    match ssh {
        Some(ssh) => format!("ssh://{ssh}/{to}/{}", place.port),
        None => format!("tcp://{to}/{}", place.port),
    }
}

/// The name that a test version of 0.4.1 gave to a connection with a tunnel. It does not say which tunnel, so it counts
/// only when no other connection of the list can have it.
fn old_id(place: &Place, list: &List) -> Option<String> {
    place.proxy()?;
    let (own, key) = (direct_id(place), Known::Cloud(place.clone()).key());
    let is_other = |known: &Known| match known {
        Known::Cloud(other) => known.key() != key && direct_id(other) == own,
        Known::File(_) => false,
    };
    (!list.read().ok()?.iter().any(is_other)).then_some(own)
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::place::{LOCAL, Net, Ssh};
    use crate::test_dir::TestDir;

    fn place(ssh: Option<&str>, host: &str) -> Place {
        let ssh = ssh.map(|host| Ssh { host: host.into(), key: None, proxy: None, settings: None });
        let net = Some(Net { ssh, proof: None });
        Place { host: host.into(), port: 7600, cert: None, login: None, net }
    }

    fn secrets(token: &str, ssh: &str) -> Secrets {
        Secrets { token: token.to_owned().into(), ssh: ssh.to_owned().into() }
    }

    #[test]
    fn each_connection_has_its_own_secrets() {
        let dir = TestDir::new("app-vault");
        let (vault, list) = (Vault::File(dir.join("app/credentials.json")), List::default());
        let all = [
            place(None, "a.example"),
            place(None, "b.example"),
            place(Some("anna@a.example"), LOCAL),
            place(Some("anna@a.example"), "b.example"),
        ];
        for (n, place) in all.iter().enumerate() {
            assert!(vault.read(place, &list).unwrap().is_none());
            vault.save(place, &secrets(&format!("hnk_{n}"), "a \"\\ü\n")).unwrap();
        }
        vault.save(&all[1], &secrets("hnk_new", "")).unwrap();
        vault.remove(&all[2], &list).unwrap();
        vault.remove(&all[2], &list).unwrap();
        let read = |place| {
            vault.read(place, &list).unwrap().map(|s| (s.token.to_string(), s.ssh.to_string()))
        };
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

    #[test]
    fn a_secret_stays_with_its_tunnel() {
        let dir = TestDir::new("app-vault-tunnel");
        let vault = Vault::File(dir.join("credentials.json"));
        let list = List::at(dir.join("databases.json"));
        let with = |proxy: Option<Proxy>| {
            let mut place = place(Some("anna@db"), LOCAL);
            place.net.as_mut().unwrap().ssh.as_mut().unwrap().proxy = proxy;
            place
        };
        let google = |project: &str, zone: &str| {
            Some(Proxy::Google(Google { project: project.into(), zone: zone.into() }))
        };
        let command = |text: &str| Some(Proxy::Command(text.into()));
        let all = [
            None,
            google("a", "z"),
            google("b", "z"),
            google("a", "y"),
            command("x"),
            command("y"),
        ]
        .map(with);
        let token = |place: &Place| vault.read(place, &list).unwrap().map(|s| s.token.to_string());
        for (n, place) in all.iter().enumerate() {
            list.add(&Known::Cloud(place.clone())).unwrap();
            vault.save(place, &secrets(&format!("hnk_{n}"), "")).unwrap();
        }
        assert_eq!(list.read().unwrap().len(), all.len());
        for (n, place) in all.iter().enumerate() {
            assert_eq!(token(place), Some(format!("hnk_{n}")));
        }
        let aliases = all.iter().filter_map(Place::alias).collect::<Vec<_>>();
        assert_eq!(aliases, ["google+a+z+db", "google+b+z+db", "google+a+y+db"]);

        // An entry without the tunnel in its name is only for the one connection that can have it.
        for place in &all[1..] {
            vault.remove(place, &list).unwrap();
            assert_eq!(token(place), None);
        }
        for place in [&all[0]].into_iter().chain(&all[2..]) {
            list.remove(&Known::Cloud(place.clone())).unwrap();
        }
        assert_eq!(token(&all[1]).unwrap(), "hnk_0");
        list.add(&Known::Cloud(all[2].clone())).unwrap();
        assert_eq!([token(&all[1]), token(&all[2])], [None, None]);
        // The entry goes away with its connection, so that the next one cannot get it.
        list.remove(&Known::Cloud(all[2].clone())).unwrap();
        vault.remove(&all[1], &list).unwrap();
        list.remove(&Known::Cloud(all[1].clone())).unwrap();
        list.add(&Known::Cloud(all[2].clone())).unwrap();
        assert_eq!(token(&all[2]), None);
    }

    /// `cargo test -p honk-connections the_store_of_this_system -- --ignored`
    #[test]
    #[ignore = "it changes the store of the system"]
    fn the_store_of_this_system_keeps_a_secret() {
        let place = place(Some("nobody@test.invalid"), "test \"honk\" $(x).invalid");
        let (vault, list) = (Vault::System, List::default());
        vault.remove(&place, &list).unwrap();
        assert!(vault.read(&place, &list).unwrap().is_none());
        for token in ["hnk_one".to_owned(), "hnk_two".to_owned(), "x".repeat(256)] {
            vault.save(&place, &secrets(&token, "pass ü \"word\"")).unwrap();
            let read = vault.read(&place, &list).unwrap().unwrap();
            assert_eq!(
                (read.token.as_str(), read.ssh.as_str()),
                (token.as_str(), "pass ü \"word\"")
            );
        }
        vault.remove(&place, &list).unwrap();
        assert!(vault.read(&place, &list).unwrap().is_none());
    }
}
