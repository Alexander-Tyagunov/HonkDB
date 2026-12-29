//! An access for a person who has none yet: a token that the server makes, and a key that Google accepts. The page first
//! shows what changes, and nothing changes before the person agrees.

use std::sync::PoisonError;

use honk_connections::access::{DAYS, NO_TOKEN, TOKEN_ENDED, is_user, user};
use honk_connections::cloud::{Account, Last, Provider, Server, only};
use honk_connections::google::{self, Help, INSTALL, Machine, Signing, accept_key};
use honk_connections::steps::{Step as Part, Steps};
use honk_connections::{Known, Place};
use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use super::page::Home;
use super::saved::{Ready, Saved, blocking, id_of};
use super::users::refused;
use crate::web::api::parse;
use crate::web::route::{Reply, Step};

pub(super) enum Prepared {
    /// The name of the user that the server must add first.
    Ready(Option<String>),
    /// The page must ask the person.
    Asks(Reply),
}

/// The name of a try is a random word of the page.
const MOST_NAME: usize = 100;
const MOST_RUNNING: usize = 32;

/// Takes a connection out of the ones on their way.
pub(super) struct Running<'h> {
    saved: &'h Saved,
    name: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut running = self.saved.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.remove(&self.name);
    }
}

/// Ends Google's program with the request, also when the person closes the page.
struct Ending(Signing);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.stop();
    }
}

fn place_of(known: &Known) -> Option<&Place> {
    let Known::Cloud(place) = known else { return None };
    place.login.is_none().then_some(place)
}

/// The reason why there is no connection, and what the person can do about it.
pub(super) fn failed(text: &str, known: &Known) -> Reply {
    let has_ssh = place_of(known).is_some_and(|place| place.way().0.is_some());
    let help = help(text);
    let text = google::plain(text.to_owned());
    Reply::json(
        &json!({ "failed": text, "help": help, "renews": has_ssh && text.contains(TOKEN_ENDED) }),
    )
}

/// The address of the installers, `sign_in`, or `token` when the person must give one.
fn help(text: &str) -> Option<&'static str> {
    let help = Help::of(text).map(|help| match help {
        Help::Install => INSTALL,
        Help::SignIn => "sign_in",
    });
    help.or_else(|| text.contains(NO_TOKEN).then_some("token"))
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
        steps: &Steps,
    ) -> Step<Prepared> {
        if let Some(secrets) = &mut ready.secrets {
            self.take_token(&id_of(&ready.known), &mut secrets.token);
        }
        let needs_token =
            |ready: &Ready| ready.secrets.as_ref().is_some_and(|s| s.token.is_empty());
        let machine = place_of(&ready.known).and_then(Machine::without_key);
        steps.plan(machine.is_some(), needs_token(ready));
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
            steps.begin(Part::Key);
            let result = blocking(move || Ok(accept_key(&machine, &signing))).await?;
            drop(ending);
            steps.end(Part::Key);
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
            steps.skip(Part::User);
            return Ok(Prepared::Ready(None));
        }
        if !is_user(&name) {
            return Err(refused("This is not a name for a user."));
        }
        Ok(Prepared::Ready(Some(name)))
    }

    /// The page can ask about the steps of this connection until the answer drops.
    pub(super) fn runs(&self, name: String, known: &Known, steps: &Steps) -> Option<Running<'_>> {
        let (saved, Known::Cloud(place)) = (self.saved.as_ref()?, known) else { return None };
        let mut running = saved.running.lock().unwrap_or_else(PoisonError::into_inner);
        if name.is_empty() || name.len() > MOST_NAME || running.len() >= MOST_RUNNING {
            return None;
        }
        running.insert(name.clone(), (place.clone(), steps.clone()));
        Some(Running { saved, name })
    }

    /// What a connection does now. It says no address and no secret.
    pub(super) fn progress(&self, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            run: String,
        }
        let Args { run } = parse(body)?;
        let running = self.own()?.running.lock().unwrap_or_else(PoisonError::into_inner);
        let steps = running.get(&run).map(|(place, steps)| {
            let part = |part: &honk_connections::steps::Part| {
                json!({ "text": part.step.text(place), "is_running": part.is_running(), "seconds": part.seconds() })
            };
            steps.all().iter().map(part).collect::<Vec<_>>()
        });
        Ok(Reply::json(&json!({ "steps": steps.unwrap_or_default() })))
    }

    /// The account of the person at a cloud, with its projects. The cloud asks for the sign-in in a page of its own.
    pub(super) async fn account(&self, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            provider: Provider,
            /// Signs in again, also when there is an account.
            is_new: bool,
        }
        let Args { provider, is_new } = parse(body)?;
        self.own()?;
        let signing = Signing::default();
        let _ending = Ending(signing.clone());
        let found = blocking(move || Ok(provider.account(&signing, is_new))).await?;
        Ok(found.map_or_else(
            |text| no_answer(&text),
            |Account { name, projects, is_cut }| {
                Reply::json(&json!({ "name": name, "projects": projects, "is_cut": is_cut }))
            },
        ))
    }

    /// The servers of one project. `only` is the one that needs no click.
    pub(super) async fn servers(&self, body: &[u8]) -> Step<Reply> {
        let InProject { provider, project } = parse(body)?;
        let list = self.own()?.list.clone();
        let signing = Signing::default();
        let _ending = Ending(signing.clone());
        let asked = project.clone();
        let found = blocking(move || Ok(provider.servers(&asked, &list, &signing))).await?;
        let shown = |server: &Server| json!({ "name": server.name, "project": project, "zone": server.zone(), "has_honk": server.has_honk });
        Ok(found.map_or_else(
            |text| no_answer(&text),
            |all| {
                let servers = all.iter().map(shown).collect::<Vec<_>>();
                Reply::json(&json!({ "servers": servers, "only": only(&all).map(shown) }))
            },
        ))
    }

    /// Keeps the project for the next form.
    pub(super) async fn project(&self, body: &[u8]) -> Step<Reply> {
        let InProject { provider, project } = parse(body)?;
        let list = self.own()?.list.clone();
        blocking(move || {
            Last::of(&list).save(provider, &project);
            Ok(Reply::json(&json!({})))
        })
        .await
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InProject {
    provider: Provider,
    project: String,
}

fn no_answer(text: &str) -> Reply {
    Reply::json(&json!({ "failed": google::plain(text.to_owned()), "help": help(text) }))
}
