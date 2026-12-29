//! An access for a person who has none yet: a token that the server makes, and a key that Google accepts. The page first
//! shows what changes, and nothing changes before the person agrees.

use std::sync::PoisonError;

use honk_connections::access::{DAYS, TOKEN_ENDED, is_user, user};
use honk_connections::google::{self, Help, INSTALL, Machine, Signing, accept_key, machines};
use honk_connections::{Known, Proxy};
use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use super::page::Home;
use super::saved::{Ready, blocking, id_of};
use super::users::refused;
use crate::web::api::parse;
use crate::web::route::{Reply, Step};

pub(super) enum Prepared {
    /// The name of the user that the server must add first.
    Ready(Option<String>),
    /// The page must ask the person.
    Asks(Reply),
}

/// Ends Google's program with the request, also when the person closes the page.
struct Ending(Signing);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// The machine for which Google must accept a key first, because the person gave no user or no key.
fn machine_of(known: &Known) -> Option<Machine> {
    let Known::Cloud(place) = known else { return None };
    let (ssh, key, _) = place.way();
    let (ssh, Proxy::Google(google)) = (ssh?, place.proxy()?) else { return None };
    let has_user = ssh.contains('@');
    let name = ssh.rsplit('@').next()?.split(':').next()?.to_owned();
    (!has_user || key.is_none()).then(|| Machine { name, google: google.clone() })
}

/// The reason why there is no connection, and what the person can do about it.
pub(super) fn failed(text: &str, known: &Known) -> Reply {
    let has_ssh =
        matches!(known, Known::Cloud(place) if place.login.is_none() && place.way().0.is_some());
    let help = help(text);
    let text = google::plain(text.to_owned());
    Reply::json(
        &json!({ "failed": text, "help": help, "renews": has_ssh && text.contains(TOKEN_ENDED) }),
    )
}

/// The address of the installers, or `sign_in`.
fn help(text: &str) -> Option<&'static str> {
    Help::of(text).map(|help| match help {
        Help::Install => INSTALL,
        Help::SignIn => "sign_in",
    })
}

impl Home {
    /// Keeps a new token until the connection is good, so that a second try needs no second user.
    pub fn keep_token(&self, id: &str, token: &Zeroizing<String>) {
        if let Some(saved) = &self.saved {
            let mut made = saved.made.lock().unwrap_or_else(PoisonError::into_inner);
            made.insert(id.to_owned(), token.clone());
        }
    }

    /// Fills an empty token with the one that the server made.
    pub(super) fn take_token(&self, id: &str, token: &mut Zeroizing<String>) {
        let Some(saved) = self.saved.as_ref().filter(|_| token.is_empty()) else { return };
        let made = saved.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(made) = made.get(id) {
            token.clone_from(made);
        }
    }

    /// The connection is good and saves the token itself.
    pub(super) fn forget_token(&self, id: &str) {
        if let Some(saved) = &self.saved {
            saved.made.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        }
    }

    /// Has all that a connection needs, or asks the person.
    pub(super) async fn prepare(
        &self,
        ready: &mut Ready,
        agreed: Option<String>,
    ) -> Step<Prepared> {
        if let Some(secrets) = &mut ready.secrets {
            self.take_token(&id_of(&ready.known), &mut secrets.token);
        }
        let needs_token =
            |ready: &Ready| ready.secrets.as_ref().is_some_and(|s| s.token.is_empty());
        let machine = machine_of(&ready.known);
        if machine.is_none() && !needs_token(ready) {
            return Ok(Prepared::Ready(None));
        }
        let Some(name) = agreed else {
            let user = needs_token(ready).then(user);
            let has_key = machine.is_some();
            return Ok(Prepared::Asks(Reply::json(
                &json!({ "access": { "user": user, "days": DAYS, "google": has_key } }),
            )));
        };
        if let (Some(machine), Known::Cloud(place)) = (machine, &ready.known) {
            let signing = Signing::default();
            let ending = Ending(signing.clone());
            let result = blocking(move || Ok(accept_key(&machine, &signing))).await?;
            drop(ending);
            match result {
                Ok((user, key)) => ready.known = Known::Cloud(place.clone().with_login(&user, key)),
                Err(text) => return Ok(Prepared::Asks(failed(&text, &ready.known))),
            }
            // The first try can have made the token, under the full name of the connection.
            if let Some(secrets) = &mut ready.secrets {
                self.take_token(&id_of(&ready.known), &mut secrets.token);
            }
        }
        if !needs_token(ready) {
            return Ok(Prepared::Ready(None));
        }
        if !is_user(&name) {
            return Err(refused("This is not a name for a user."));
        }
        Ok(Prepared::Ready(Some(name)))
    }

    /// Lists the machines of the person in Google Cloud. Google asks for the sign-in in a page of its own.
    pub(super) async fn google(&self, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            /// Signs in again, also when there is an account.
            is_new: bool,
        }
        let Args { is_new } = parse(body)?;
        self.own()?;
        let signing = Signing::default();
        let _ending = Ending(signing.clone());
        let found = blocking(move || Ok(machines(&signing, is_new))).await?;
        Ok(Reply::json(&match found {
            Ok(found) => {
                let all = found.all.iter().map(|Machine { name, google }| {
                    json!({ "name": name, "project": google.project, "zone": google.zone })
                });
                json!({ "account": found.account, "machines": all.collect::<Vec<_>>() })
            }
            Err(text) => json!({ "failed": google::plain(text.clone()), "help": help(&text) }),
        }))
    }
}
