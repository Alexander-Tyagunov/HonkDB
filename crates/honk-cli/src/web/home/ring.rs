//! The databases on a server that this computer joined, at the start page.
//!
//! The key ring has two keys for each of them. The one that reads and writes is here after the person typed
//! the password one time, and until the sign-in ends. It goes to the process of its own database, and to
//! no other one. The other key signs a change of the users. It is here only for one change, which needs the
//! password again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use hyper::StatusCode;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};
use zeroize::Zeroizing;

use super::message::{Found, FoundRole};
use super::page::Home;
use super::users::refused;
use crate::ring::file::{self, Entry, Of};
use crate::ring::keys::{ConfirmKey, ToSign};
use crate::users::orders::{Done, Order, Shown};
use crate::web::api::{broken, no_server, parse};
use crate::web::errors::of_server;
use crate::web::identity::Server;
use crate::web::memory::Memory;
use crate::web::password;
use crate::web::route::{Reply, Step};
use crate::web::secret::{Password, ServerToken};
use crate::web::upstream::{Call, Upstream};

/// For the answers of a server that are in the memory at one time.
const MEMORY: usize = 64 << 20;

/// A database of the key ring.
pub struct Joined {
    /// The file of the key ring.
    ring: PathBuf,
    of: Of,
    upstream: Upstream,
    memory: Memory,
}

/// What signs one change.
struct Signer {
    token: ServerToken,
    confirm: ConfirmKey,
}

impl Joined {
    pub fn new(ring: PathBuf, of: Of, server: Server) -> Self {
        Self { ring, of, upstream: Upstream::new(server), memory: Memory::new(MEMORY) }
    }

    /// Finds the keys again. The address, the certificate and the name must be the ones from the start.
    fn entry<'r>(&self, ring: &'r file::Ring) -> Result<&'r Entry> {
        let entry = ring.entries.iter().find(|entry| entry.of == self.of);
        entry.context("the key ring changed. Start honk web-view again")
    }

    fn signer(&self, password: &str) -> Result<Signer> {
        let ring = load(&self.ring)?;
        let entry = self.entry(&ring)?;
        let opener = ring.open(&self.ring, password, true)?;
        let token = ServerToken::new(entry.token(&opener)?).context("a key is damaged")?;
        Ok(Signer { token, confirm: entry.confirm_key(&opener)? })
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        call: Call,
        token: &ServerToken,
        signature: Option<&str>,
        body: &[u8],
    ) -> Step<T> {
        let room = self.memory.room(0);
        let answer =
            self.upstream.send_signed(call, (Some(token), signature), body, room, &|| true).await;
        let answer = answer.map_err(|error| no_server(&error))?;
        let answer = answer.ok_or_else(|| broken("a request did not go out"))?;
        match answer.status {
            StatusCode::OK => serde_json::from_slice(&answer.body)
                .map_err(|_| broken("a database server answered in another form")),
            StatusCode::UNAUTHORIZED => Err(refused(
                "The database does not accept the keys of this computer any more. Join it again with honk login add.",
            )),
            _ => Err(of_server(&answer)),
        }
    }

    async fn sign<T: DeserializeOwned>(&self, call: Call, signer: &Signer, body: &[u8]) -> Step<T> {
        let to_sign: ToSign = self.ask(Call::Sign, &signer.token, None, b"").await?;
        let (method, path) = call.address();
        let signature = signer.confirm.sign(&to_sign, method, path, body);
        let signature = signature.map_err(|error| broken(&format!("{error:#}")))?;
        self.ask(call, &signer.token, Some(&signature), body).await
    }

    pub async fn users(&self, token: &ServerToken) -> Step<Vec<Shown>> {
        #[derive(Deserialize)]
        struct List {
            users: Vec<Shown>,
        }
        Ok(self.ask::<List>(Call::Users, token, None, b"").await?.users)
    }

    /// The roles and the collections, as [`super::link::Roles`] finds them in a file.
    pub async fn found(&self, token: &ServerToken) -> Step<Found> {
        #[derive(Deserialize)]
        struct Role {
            name: String,
            rule: String,
            error: Option<String>,
        }
        #[derive(Deserialize)]
        struct Rules {
            #[serde(default)]
            roles: Vec<Role>,
        }
        #[derive(Deserialize)]
        struct Collection {
            name: String,
            #[serde(default)]
            memory: bool,
        }
        #[derive(Deserialize)]
        struct Schema {
            collections: Vec<Collection>,
        }
        let rules = self.ask::<Rules>(Call::Rules, token, None, b"");
        let schema = self.ask::<Schema>(Call::Schema, token, None, b"");
        let (rules, schema) = tokio::try_join!(rules, schema)?;
        let (memory, others): (Vec<_>, Vec<_>) =
            schema.collections.into_iter().partition(|collection| collection.memory);
        let role =
            |Role { name, rule, error }| FoundRole { name, rule, is_broken: error.is_some() };
        Ok(Found {
            roles: rules.roles.into_iter().map(role).collect(),
            collections: others.into_iter().map(|collection| collection.name).collect(),
            memory: memory.into_iter().next().map(|collection| collection.name),
        })
    }
}

fn load(path: &Path) -> Result<file::Ring> {
    file::load(path)?.context("the key ring is gone")
}

impl Home {
    /// Opens the keys of all databases here with the password of the key ring, for this sign-in.
    pub(super) async fn unlock(self: &Arc<Self>, id: &str, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            password: Password,
        }
        let Args { password } = parse(body)?;
        let joined = self.lock().0.joined();
        let Some(ring) = joined.first().map(|(_, joined)| joined.ring.clone()) else {
            return Err(refused("No database here is from the key ring."));
        };
        let work = move || {
            let all = load(&ring)?;
            let opener = all.open(&ring, &password, false)?;
            let mut tokens = Vec::new();
            for (at, joined) in joined {
                // One database whose keys are not good must not close the others.
                if let Ok(token) = joined.entry(&all).and_then(|entry| entry.token(&opener)) {
                    tokens.push((at, token));
                }
            }
            ensure!(!tokens.is_empty(), "the key ring changed. Start honk web-view again");
            Ok(tokens)
        };
        let tokens = self.with_ring(work).await?;
        let mut state = self.lock().0;
        // The person can have signed out in the meantime.
        if !state.sign_ins.is_there(id) {
            return Err(Reply::signed_out());
        }
        state.tokens.insert(id.to_owned(), tokens.into_iter().collect());
        Ok(Reply::json(&json!({ "unlocked": true })))
    }

    /// Opening the ring takes much memory and time, so this does it one time after the other.
    async fn with_ring<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Step<T> {
        let _turn = self.ring_turn.lock().await;
        super::users::blocking(work).await
    }

    /// The token of a database for this sign-in.
    pub(super) fn token(&self, id: &str, database: usize) -> Step<ServerToken> {
        let token = self.lock().0.token(id, database).ok_or_else(locked)?;
        ServerToken::new(token).ok_or_else(|| broken("a key is damaged"))
    }

    async fn signer(&self, joined: &Arc<Joined>, password: Option<Password>) -> Step<Signer> {
        let Some(password) = password.filter(|text| text.len() <= password::MOST) else {
            return Err(refused("This change needs the password of your key ring."));
        };
        let joined = Arc::clone(joined);
        self.with_ring(move || joined.signer(&password)).await
    }

    pub(super) async fn change_there(
        &self,
        joined: &Arc<Joined>,
        order: &Order,
        password: Option<Password>,
    ) -> Step<Done> {
        let signer = self.signer(joined, password).await?;
        super::users::refuse_admin(order, &joined.users(&signer.token).await?)?;
        let body = serde_json::to_vec(order).map_err(|error| broken(&error.to_string()))?;
        joined.sign(Call::ChangeUsers, &signer, &body).await
    }

    pub(super) async fn add_role_there(
        &self,
        joined: &Arc<Joined>,
        (name, rule): (&str, &str),
        password: Option<Password>,
    ) -> Step<()> {
        let signer = self.signer(joined, password).await?;
        // Without a role of this name, so nobody gets other rights by it.
        let change = json!({ "op": "set_role", "name": name, "rule": rule, "expected": null });
        let body = json!({ "changes": [change] }).to_string();
        let call = Call::Write { is_dry: false };
        let done: Json = joined.sign(call, &signer, body.as_bytes()).await?;
        if done["committed"] == true { Ok(()) } else { Err(broken("a server saved no role")) }
    }
}

/// The page asks for the password of the key ring then.
pub(super) fn locked() -> Reply {
    Reply::error(StatusCode::LOCKED, "Type the password of your key ring first.")
}

/// Tokens in the state, by the place of their database.
pub(super) type Tokens = std::collections::HashMap<usize, Zeroizing<String>>;
