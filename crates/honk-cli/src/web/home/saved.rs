//! The connections that the person saved, on the start page of a `honk web-view` without a database.
//!
//! The list and the secrets are the ones of the desktop app, see [`honk_connections`]. The page gets no secret back: a
//! saved token goes from the store of the system to the process of its own database. It goes only to the address that it
//! was saved for, so a page that changes the address must also give the token.
//!
//! A program for the tunnel comes only from the desktop app. A request to this page can keep it and never bring one.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Error;
use honk_connections::access::{DAYS, user};
use honk_connections::cloud::{Last, Provider};
use honk_connections::fields::{Fields, token_in};
use honk_connections::keys;
use honk_connections::known::Key;
use honk_connections::label::{Label, Tint};
use honk_connections::steps::Steps;
use honk_connections::text::shown;
use honk_connections::{Known, List, Origin, Place, Proxy, Secrets, Vault};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use super::access::{Prepared, failed};
use super::message::Hidden;
use super::page::Home;
use super::users::refused;
use crate::token::hash;
use crate::web::api::{broken, nothing, parse};
use crate::web::databases;
use crate::web::route::{Reply, Step};

/// The most bytes of a password for `ssh`.
const MOST_SECRET: usize = 2048;

/// The list of the person, and the way to start a process.
pub struct Saved {
    pub list: List,
    pub vault: Vault,
    pub wishes: mpsc::Sender<Wish>,
    /// The tokens that the page made on a server, until the first good connection. The key is the name of the
    /// connection.
    pub made: Mutex<HashMap<String, Zeroizing<String>>>,
    /// The connections on their way, with the names that the page gave them.
    pub running: Mutex<HashMap<String, (Place, Steps)>>,
}

/// A database that must open. When nobody waits for the answer any more, its process ends.
pub struct Wish {
    pub id: String,
    pub name: String,
    pub known: Known,
    /// `None` for a file, and for the key ring.
    pub secrets: Option<Secrets>,
    /// The fingerprint of a new computer that the person accepted.
    pub trust: Option<String>,
    /// The server must first add a user with this name. The person agreed to it.
    pub makes: Option<String>,
    /// What the page shows on the way.
    pub steps: Steps,
    pub answer: oneshot::Sender<Result<Begun, Refusal>>,
}

pub struct Begun {
    /// The place in the list of the databases.
    pub at: usize,
    /// The SHA-256 of the certificate of the server.
    pub proof: Option<String>,
}

pub struct Refusal {
    pub text: String,
    /// What only the person can decide, see [`crate::remote::reach::Unknown`].
    pub unknown: Option<Json>,
}

/// What the person wrote.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    /// The connection that it replaces.
    id: Option<String>,
    name: String,
    color: Option<Tint>,
    fields: Fields,
    /// Empty for the saved one.
    token: Hidden,
    secret: Hidden,
    /// Saves the token and the password too.
    keeps: bool,
}

/// A connection that is ready for a start.
pub(super) struct Ready {
    pub known: Known,
    /// The connection from before, when the person changed it.
    old: Option<Known>,
    label: Label,
    pub secrets: Option<Secrets>,
    keeps: bool,
}

/// The name of a connection for the page. It stays the same when another window changes the list.
pub(super) fn id_of(known: &Known) -> String {
    hash(&match known.key() {
        Key::File(path) => json!(["file", path.to_string_lossy()]).to_string(),
        Key::Cloud { ssh, proxy, to, port, login } => {
            json!(["cloud", ssh, proxy, to, port, login]).to_string()
        }
    })
}

/// The name that the person gave, or the one of the file or the computer.
fn name_of(known: &Known, label: Option<&Label>) -> String {
    let name = match (label.map(|label| label.name.as_str()), known) {
        (Some(name), _) if !name.is_empty() => name.to_owned(),
        (_, Known::File(path)) => {
            path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
        }
        (_, Known::Cloud(place)) => place.computer().to_owned(),
    };
    databases::name(&name)
}

fn find(list: &List, id: &str) -> Step<Known> {
    let all = list.read().map_err(|error| refused(&error))?;
    let known = all.into_iter().find(|known| id_of(known) == id);
    known.ok_or_else(|| refused("This connection is not in the list any more."))
}

fn label_of(list: &List, known: &Known) -> Label {
    // The names are only for the eyes, so a damaged file of them stops nothing.
    list.labels().read().ok().and_then(|mut all| all.remove(&known.key())).unwrap_or_default()
}

/// A person writes `~` for the home folder, as in a terminal.
fn full(path: PathBuf) -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path,
    }
}

impl Draft {
    fn ready(self, list: &List, vault: &Vault) -> Step<Ready> {
        let Self { id, name, color, mut fields, token, secret, keeps } = self;
        let old = id.map(|id| find(list, &id)).transpose()?;
        let old_place = match &old {
            Some(Known::Cloud(place)) if place.login.is_none() => Some(place),
            Some(_) => return Err(refused("This entry has nothing to edit.")),
            None => None,
        };
        if let Some(ssh) = &mut fields.ssh {
            ssh.key = ssh.key.take().filter(|key| !key.as_os_str().is_empty()).map(full);
            if ssh.key.as_ref().is_some_and(|key| !key.is_absolute()) {
                return Err(refused(
                    "Write the full path of the private key, or start it with ~/.",
                ));
            }
            let is_new = |proxy: &Proxy| Some(proxy) != old_place.and_then(Place::proxy);
            if ssh.proxy.as_ref().is_some_and(|p| matches!(p, Proxy::Command(_)) && is_new(p)) {
                return Err(refused("Only the desktop app can set a command for the tunnel."));
            }
        }
        let cert = old_place.and_then(|place| place.cert.clone());
        let place = fields.place(old_place, cert).map_err(refused)?;
        let label = Label { name, color }.cleaned();
        label.check().map_err(refused)?;
        let known = Known::Cloud(place.clone());
        if !known.is_possible() {
            return Err(refused("This address is not possible."));
        }
        if secret.0.len() > MOST_SECRET {
            return Err(refused("The password of SSH is too long."));
        }
        // A saved secret never goes to another address than the one that the person saved it for.
        let is_same = old.as_ref().is_some_and(|old| old.is_same(&known));
        let saved = match is_same && (token.0.is_empty() || secret.0.is_empty()) {
            true => vault.read(&place, list).map_err(|error| refused(&error))?,
            false => None,
        };
        let (old_token, old_ssh) = saved.map(|saved| (saved.token, saved.ssh)).unzip();
        // The owner of a server that `ssh` reaches can get one there, see [`super::access`].
        let none = fields.ssh.is_some().then(Zeroizing::default);
        let token = token_in(&token.0).or(old_token).or(none).ok_or_else(|| {
            refused(if old.is_some() && !is_same {
                "The address is another one now, so paste the token again."
            } else {
                "Paste the token of the database."
            })
        })?;
        let ssh = match &fields.ssh {
            Some(_) if secret.0.is_empty() => old_ssh.unwrap_or_default(),
            Some(_) => secret.0,
            None => Zeroizing::default(),
        };
        Ok(Ready { known, old, label, secrets: Some(Secrets { token, ssh }), keeps })
    }
}

impl Ready {
    /// Keeps the connection, and what the last connection found out about its server.
    fn save(mut self, list: &List, vault: &Vault, proof: Option<String>) -> Result<Known, String> {
        let Known::Cloud(place) = self.known else { return Ok(self.known) };
        let place = place.with_proof(proof);
        self.known = Known::Cloud(place.clone());
        list.add(&self.known)?;
        if let Some(old) = self.old.filter(|old| !old.is_same(&self.known)) {
            if let Known::Cloud(old) = &old {
                vault.remove(old, list)?;
            }
            list.remove(&old)?;
        }
        list.labels().save(&self.known, &self.label, || list.read())?;
        match &self.secrets {
            Some(secrets) if self.keeps => vault.save(&place, secrets)?,
            _ => vault.remove(&place, list)?,
        }
        Ok(self.known)
    }
}

/// The store of the system can ask the person for a password, and that takes time.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Step<T> + Send + 'static,
) -> Step<T> {
    tokio::task::spawn_blocking(work).await.map_err(|_| broken("the work with the list stopped"))?
}

impl Home {
    pub(super) fn own(&self) -> Step<&Saved> {
        self.saved.as_ref().ok_or_else(nothing)
    }

    fn list_and_vault(&self) -> Step<(List, Vault)> {
        let saved = self.own()?;
        Ok((saved.list.clone(), saved.vault.clone()))
    }

    /// The list, without a secret.
    pub(super) async fn saved(&self) -> Step<Reply> {
        let (list, vault) = self.list_and_vault()?;
        let all = blocking(move || {
            let all = list.read().map_err(|error| refused(&error))?;
            // A damaged file of the names must not hide the databases.
            let labels = list.labels().read().unwrap_or_default();
            let files = keys::all();
            let text = |path: &PathBuf| path.to_str().map(str::to_owned);
            let found = files.iter().filter_map(text).collect::<Vec<_>>();
            let all = all
                .into_iter()
                .map(|known| {
                    let label = labels.get(&known.key());
                    let (name, color) = (name_of(&known, label), label.and_then(|l| l.color));
                    let (place, can_edit) = match &known {
                        Known::File(path) => (shown(&path.to_string_lossy()), false),
                        Known::Cloud(place) => (shown(&place.shown()), place.login.is_none()),
                    };
                    (id_of(&known), json!({ "name": name, "color": color, "place": place, "origin": Origin::of(&known), "can_edit": can_edit }))
                })
                .collect::<Vec<_>>();
            let project = Last::of(&list).read(Provider::Google);
            Ok((all, found, vault.note(), project))
        });
        let (all, found, note, project) = all.await?;
        let all = all.into_iter().map(|(id, mut one)| {
            // The place in the other list, when it is open.
            one["at"] = self.running(&id).into();
            one["id"] = id.into();
            one
        });
        Ok(Reply::json(&json!({
            "saved": all.collect::<Vec<_>>(), "keys": found, "note": note, "project": project,
            // The page shows the name of the new user before the person selects Connect.
            "access": { "user": user(), "days": DAYS },
        })))
    }

    /// The fields of one connection. It says only that there is a token.
    pub(super) async fn connection(&self, body: &[u8]) -> Step<Reply> {
        let Id { id } = parse(body)?;
        let (list, vault) = self.list_and_vault()?;
        blocking(move || {
            let known = find(&list, &id)?;
            let Known::Cloud(place) = &known else { return Err(refused("This is a file.")) };
            let secrets = vault.read(place, &list).map_err(|error| refused(&error))?;
            let Label { name, color } = label_of(&list, &known);
            Ok(Reply::json(&json!({
                "name": name, "color": color, "fields": Fields::of(place),
                "has_token": secrets.is_some(),
                "has_secret": secrets.is_some_and(|secrets| !secrets.ssh.is_empty()),
            })))
        })
        .await
    }

    /// Opens a saved connection, or one that the person wrote. The answer has a database, a question, or an error.
    pub(super) async fn connect(self: &Arc<Self>, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            id: Option<String>,
            draft: Option<Draft>,
            /// The fingerprint of a new computer that the person accepted.
            trust: Option<String>,
            /// The same for the certificate of the server.
            proof: Option<String>,
            /// The person agreed to the changes at the server and at Google, with this name for the new user.
            access: Option<String>,
            /// The saved token ended, so the server must make a new one.
            #[serde(default)]
            renews: bool,
            /// The name of this try, for the questions about its steps.
            #[serde(default)]
            run: String,
        }
        let Args { id, draft, trust, proof: accepted, access, renews, run } = parse(body)?;
        if let (Some(id), None) = (&id, &draft)
            && let Some(at) = self.running(id)
        {
            return Ok(Reply::json(&json!({ "database": at })));
        }
        let (list, vault) = self.list_and_vault()?;
        let ready = blocking(move || match (id, draft) {
            (_, Some(draft)) => draft.ready(&list, &vault).map(Some),
            (Some(id), None) => {
                let known = find(&list, &id)?;
                let label = label_of(&list, &known);
                let secrets = match &known {
                    Known::Cloud(place) if place.login.is_none() => {
                        let secrets = vault.read(place, &list).map_err(|error| refused(&error))?;
                        let Some(secrets) = secrets else { return Ok(None) };
                        Some(secrets)
                    }
                    _ => None,
                };
                Ok(Some(Ready { known, old: None, label, secrets, keeps: true }))
            }
            (None, None) => Err(refused("There is nothing to open.")),
        });
        // Nobody saved the token yet.
        let Some(mut ready) = ready.await? else {
            return Ok(Reply::json(&json!({ "needs_token": true })));
        };
        if let Some(secrets) = ready.secrets.as_mut().filter(|_| renews) {
            secrets.token = Zeroizing::default();
        }
        let steps = Steps::default();
        let _running = self.runs(run, &ready.known, &steps);
        let makes = match self.prepare(&mut ready, access, &steps).await? {
            Prepared::Ready(makes) => makes,
            Prepared::Asks(answer) => return Ok(answer),
        };
        if let (Some(_), Known::Cloud(place)) = (&accepted, &ready.known) {
            ready.known = Known::Cloud(place.clone().with_proof(accepted));
        }
        let (answer, begun) = oneshot::channel();
        let wish = Wish {
            id: id_of(&ready.known),
            name: name_of(&ready.known, Some(&ready.label)),
            known: ready.known.clone(),
            secrets: ready.secrets.clone(),
            trust,
            makes,
            steps,
            answer,
        };
        let sent = self.own()?.wishes.send(wish).await;
        sent.map_err(|_| broken("the start page ends"))?;
        let begun = begun.await.map_err(|_| broken("a start of a database stopped"))?;
        let Begun { at, proof } = match begun {
            Ok(begun) => begun,
            Err(Refusal { unknown: Some(unknown), .. }) => {
                let secret = &unknown["secret"];
                let text = secret["question"]
                    .as_str()
                    .map(|text| honk_connections::errors::question(text, secret["key"].as_str()));
                return Ok(Reply::json(&json!({ "unknown": unknown, "question": text })));
            }
            Err(Refusal { text, .. }) => return Ok(failed(&text, &ready.known)),
        };
        if let Some(secrets) = &mut ready.secrets {
            self.take_token(&id_of(&ready.known), &mut secrets.token);
            self.forget_token(&id_of(&ready.known));
        }
        let (list, vault) = self.list_and_vault()?;
        // The database is open, so an error here is only a note.
        let saved = blocking(move || Ok(ready.save(&list, &vault, proof).err())).await?;
        Ok(Reply::json(&json!({ "database": at, "problem": saved })))
    }

    fn running(&self, id: &str) -> Option<usize> {
        let state = self.lock().0;
        state.databases.iter().position(|one| one.out.is_some() && one.id.as_deref() == Some(id))
    }

    /// Saves a connection without a start.
    pub(super) async fn save(&self, body: &[u8]) -> Step<Reply> {
        let draft: Draft = parse(body)?;
        let (list, vault) = self.list_and_vault()?;
        blocking(move || {
            let ready = draft.ready(&list, &vault)?;
            let Known::Cloud(place) = &ready.known else { return Err(nothing()) };
            if ready.secrets.as_ref().is_some_and(|secrets| secrets.token.is_empty()) {
                return Err(refused("Paste a token, or press Connect and HonkDB makes one."));
            }
            let proof = place.proof().map(str::to_owned);
            let known = ready.save(&list, &vault, proof).map_err(|error| refused(&error))?;
            Ok(Reply::json(&json!({ "id": id_of(&known) })))
        })
        .await
    }

    /// Takes a connection out of the list, with its secrets. The database keeps its data.
    pub(super) async fn forget(&self, body: &[u8]) -> Step<Reply> {
        let Id { id } = parse(body)?;
        let (list, vault) = self.list_and_vault()?;
        blocking(move || {
            let known = find(&list, &id)?;
            // The secrets come first: an entry without its token is better than a token that nobody sees.
            if let Known::Cloud(place) = &known {
                vault.remove(place, &list).map_err(|error| refused(&error))?;
            }
            list.remove(&known).map_err(|error| refused(&error))?;
            let labels = list.labels().save(&known, &Label::default(), || list.read());
            labels.map_err(|error| refused(&error))?;
            Ok(Reply::json(&json!({ "forgotten": true })))
        })
        .await
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Id {
    id: String,
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self { text: honk_connections::text::sentence(&format!("{error:#}")), unknown: None }
    }
}
