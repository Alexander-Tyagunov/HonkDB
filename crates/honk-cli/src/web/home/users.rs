//! The users of the databases, on the start page.
//!
//! No page of a database can change users: such a page shows data that others wrote, and its session never has
//! this right. Here the person sees the change in the words of this page, on an address of its own. A new
//! token goes only to this page, and never through the process of a database.
//!
//! An admin is out of reach here: only the command makes, changes or removes one.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Error;
use hyper::StatusCode;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;

use super::message::{Down, Found, Up};
use super::page::{Home, Way, stopped};
use crate::users::orders::{Order, Shown, list};
use crate::users::{Grant, Role};
use crate::web::api::{broken, not_valid, parse};
use crate::web::databases::shown;
use crate::web::route::{Reply, Step};
use crate::web::secret::Password;

/// A new role waits for the other writers of the database.
const ANSWER_TIME: Duration = Duration::from_secs(30);
/// The most questions to one database without an answer.
const MOST_ASKS: usize = 8;

/// The questions to one database that wait for an answer.
#[derive(Default)]
pub struct Asks {
    last: u64,
    waiting: Vec<(u64, oneshot::Sender<Up>)>,
}

impl Asks {
    fn add(&mut self) -> Option<(u64, oneshot::Receiver<Up>)> {
        self.waiting.retain(|(_, waits)| !waits.is_closed());
        if self.waiting.len() >= MOST_ASKS {
            return None;
        }
        self.last += 1;
        let (send, answer) = oneshot::channel();
        self.waiting.push((self.last, send));
        Some((self.last, answer))
    }

    /// An answer that nobody waits for goes away.
    pub fn answer(&mut self, ask: u64, answer: Up) {
        if let Some(at) = self.waiting.iter().position(|(other, _)| *other == ask) {
            let _ = self.waiting.swap_remove(at).1.send(answer);
        }
    }
}

impl Home {
    /// The users of a database, and what a new one can get.
    pub(super) async fn users(self: &Arc<Self>, id: &str, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            database: usize,
        }
        let Args { database } = parse(body)?;
        let way = self.way(database)?;
        let is_joined = matches!(way, Way::Joined(_));
        let (found, users) = match way {
            Way::File(file) => (self.roles(database).await?, blocking(move || list(&file)).await?),
            Way::Joined(joined) => {
                let token = self.token(id, database)?;
                tokio::try_join!(joined.found(&token), joined.users(&token))?
            }
            Way::Token => return Err(only_a_token()),
        };
        let roles: Vec<_> = found
            .roles
            .iter()
            .map(|role| json!({ "name": role.name, "rule": shown(&role.rule), "is_broken": role.is_broken }))
            .collect();
        Ok(Reply::json(&json!({
            "users": users, "roles": roles, "collections": found.collections, "memory": found.memory,
            "wants_password": is_joined,
        })))
    }

    /// Makes one change of one user.
    pub(super) async fn change_user(self: &Arc<Self>, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            database: usize,
            order: Order,
            /// The password of the key ring, for a database from it.
            password: Option<Password>,
        }
        let Args { database, order, password } = parse(body)?;
        let way = self.way(database)?;
        if let Order::Add { role, .. } | Order::Change { role: Some(role), .. } = &order
            && Grant::parse(role) == Grant::All(Role::Admin)
        {
            return Err(only_by_command());
        }
        let file = match way {
            Way::File(file) => file,
            Way::Joined(joined) => {
                let done = self.change_there(&joined, &order, password).await?;
                return Ok(Reply::json(&json!(done)));
            }
            Way::Token => return Err(only_a_token()),
        };
        if let Some(role) = order.database_role() {
            let found = self.roles(database).await?.roles;
            if !found.iter().any(|one| one.name == role && !one.is_broken) {
                return Err(refused("The database has no such role, or its rule does not work."));
            }
        }
        let done = blocking(move || {
            if let Err(refusal) = refuse_admin(&order, &list(&file)?) {
                return Ok(Err(refusal));
            }
            order.run(&file).map(Ok)
        });
        let done = done.await??;
        Ok(Reply::json(&json!(done)))
    }

    /// Makes a role for a user with access to only some collections. It never changes one that is there.
    pub(super) async fn add_role(self: &Arc<Self>, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            database: usize,
            name: String,
            rule: String,
            password: Option<Password>,
        }
        let Args { database, name, rule, password } = parse(body)?;
        match self.way(database)? {
            Way::File(_) => {}
            Way::Joined(joined) => {
                self.add_role_there(&joined, (&name, &rule), password).await?;
                return Ok(Reply::json(&json!({ "added": true })));
            }
            Way::Token => return Err(only_a_token()),
        }
        match self.ask(database, |ask| Down::AddRole { ask, name, rule }).await? {
            Up::RoleAdded { done: Ok(()), .. } => Ok(Reply::json(&json!({ "added": true }))),
            Up::RoleAdded { done: Err(reason), .. } => Err(refused(&shown(&reason))),
            _ => Err(broken("a database gave another answer")),
        }
    }

    fn way(&self, database: usize) -> Step<Way> {
        let state = self.lock().0;
        let database = state.databases.get(database).ok_or_else(not_valid)?;
        if database.out.is_none() {
            return Err(stopped(&database.shown.name));
        }
        Ok(database.way.clone())
    }

    async fn roles(&self, database: usize) -> Step<Found> {
        match self.ask(database, |ask| Down::Roles { ask }).await? {
            Up::Roles { found: Ok(found), .. } => Ok(found),
            Up::Roles { found: Err(reason), .. } => Err(refused(&shown(&reason))),
            _ => Err(broken("a database gave another answer")),
        }
    }

    async fn ask(&self, database: usize, question: impl FnOnce(u64) -> Down) -> Step<Up> {
        let (name, answer) = {
            let mut state = self.lock().0;
            let database = state.databases.get_mut(database).ok_or_else(not_valid)?;
            let name = database.shown.name.clone();
            if database.out.is_none() {
                return Err(stopped(&name));
            }
            let (ask, answer) = database.asks.add().ok_or_else(Reply::busy)?;
            database.send(question(ask));
            (name, answer)
        };
        match tokio::time::timeout(ANSWER_TIME, answer).await {
            Ok(answer) => answer.map_err(|_| stopped(&name)),
            Err(_) => Err(Reply::busy()),
        }
    }
}

/// The file of the users is on a disk, which can be slow.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Step<T> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|_| broken("a change of the users stopped"))?;
    done.map_err(|error| refused(&shown(&format!("{error:#}"))))
}

pub(super) fn refused(message: &str) -> Reply {
    Reply::error(StatusCode::BAD_REQUEST, message)
}

fn only_a_token() -> Reply {
    refused(
        "This page has only a token for this database. Join it with honk login add to change its users here.",
    )
}

/// Refuses a change of an admin.
pub(super) fn refuse_admin(order: &Order, users: &[Shown]) -> Step<()> {
    let user = users.iter().find(|user| user.name.eq_ignore_ascii_case(order.name()));
    let is_admin = user.is_some_and(|user| user.role == Some(Role::Admin));
    if is_admin { Err(only_by_command()) } else { Ok(()) }
}

fn only_by_command() -> Reply {
    refused("Only the command honk user makes, changes or removes an admin.")
}
