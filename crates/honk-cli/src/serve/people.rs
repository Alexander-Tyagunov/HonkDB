//! `/v1/join` and `/v1/users`: a computer of a person joins, and an admin manages the users.

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::http::request::Parts;
use serde_json::json;

use super::api::App;
use super::errors::{self, Code, parse};
use super::limits::network;
use super::request::Peer;
use super::route::{Reply, Step};
use crate::log;
use crate::mcp::Client;
use crate::users::orders::{self, Order};
use crate::users::people::{self, Joined, Joining, NewKeys};

/// The most bytes of a request to join. Nobody knows the client yet.
const MAX_JOIN: usize = 4096;
const JOIN_TIME: Duration = Duration::from_secs(10);
/// The requests to join that run at one time.
pub(super) const JOINS: usize = 4;

impl App {
    /// Changes a one-time password for the two keys of a computer. It returns the name of the user too,
    /// for the log.
    pub(super) async fn join(
        self: &Arc<Self>,
        peer: Peer,
        slot: &mut Option<Incoming>,
    ) -> Step<(Reply, String)> {
        let body = slot.take().ok_or_else(Reply::crashed)?;
        let body = tokio::time::timeout(JOIN_TIME, Limited::new(body, MAX_JOIN).collect()).await;
        let late = |_| Reply::error(Code::REQUEST_TIMEOUT, "the request did not arrive in time");
        let wrong = |_| {
            let message = "a request to join can have 4 KiB, and it must be complete";
            Reply::error(Code::REQUEST_TOO_LARGE, message)
        };
        let body = body.map_err(late)?.map_err(wrong)?.to_bytes();
        errors::check(&body)?;
        // The error of the parser could repeat the one-time password.
        let joining = parse::<Joining>(&body).map_err(Reply::without_values)?;
        // After the body, so that slow bodies of strangers do not keep the places.
        let Ok(place) = Arc::clone(&self.joins).try_acquire_owned() else {
            return Err(Reply::busy());
        };
        let app = Arc::clone(self);
        let work = tokio::task::spawn_blocking(move || {
            // The work goes on when the client is gone, and it keeps its place until its end.
            let _place = place;
            people::join(app.users.db(), &joining)
        });
        let joined = work.await.map_err(|_| Reply::crashed())?.map_err(|error| {
            log::error(&format!("{error:#}"));
            Reply::error(Code::INTERNAL, "the server cannot use the file of its users, see its log")
        })?;
        match joined {
            Joined::Yes { user, is_new } => {
                if is_new {
                    log::line(&json!({ "event": "joined", "user": user.name }));
                }
                let answer = json!({
                    "user": user.name,
                    "role": user.only.is_none().then_some(user.role),
                    "database_role": user.only,
                    "instance": self.instance,
                });
                Ok((Reply::json(answer.to_string()), user.name))
            }
            Joined::Unknown => Err(match self.logins.failed(network(peer.from), Instant::now()) {
                Some(wait) => {
                    Reply::error(Code::RATE_LIMITED, "too many wrong one-time passwords").wait(wait)
                }
                None => {
                    let message = "the one-time password is wrong or too old";
                    Reply::error(Code::UNAUTHORIZED, message)
                        .hint("it works one time and for 24 hours. Ask an admin for a new one")
                }
            }),
            Joined::Used => Err(Reply::error(
                Code::ALREADY_USED,
                "another computer used this one-time password already",
            )
            .hint(
                "if this was not you, somebody else has your access: tell an admin at once. The \
                 admin stops all computers with: honk user invite --end-others",
            )),
            Joined::Refused(why) => Err(Reply::error(Code::INVALID_REQUEST, &why)),
        }
    }

    /// Changes the two keys of the computer that asks, for example after its person has a new password.
    pub(super) async fn renew(
        self: &Arc<Self>,
        parts: &Parts,
        client: &Client,
        body: Bytes,
    ) -> Step<Reply> {
        let user = client.token.clone().ok_or_else(Reply::crashed)?;
        if !self.is_signed(parts, client, &body)? {
            let message = "new keys need a signature with the old one";
            return Err(Reply::error(Code::FORBIDDEN, message));
        }
        self.blocking((), move |app| {
            let keys: NewKeys = parse(&body).map_err(Reply::without_values)?;
            let done = people::renew(app.users.db(), &user, &keys);
            done.map_err(|error| app.refused(&error))?;
            Ok(Reply::json(json!({ "user": user.name }).to_string()))
        })
        .await
    }

    /// The list of the users, for an admin.
    pub(super) async fn users(self: &Arc<Self>) -> Step<Reply> {
        self.blocking((), |app| {
            let users = orders::list(app.users.db()).map_err(|error| app.refused(&error))?;
            Ok(Reply::json(json!({ "users": users }).to_string()))
        })
        .await
    }

    /// Changes one user. Each change needs a signature.
    pub(super) async fn change_users(
        self: &Arc<Self>,
        parts: &Parts,
        client: &Client,
        body: Bytes,
    ) -> Step<Reply> {
        if !self.is_signed(parts, client, &body)? {
            return Err(only_signed());
        }
        self.blocking((), move |app| {
            let order: Order = parse(&body).map_err(Reply::without_values)?;
            if let Some(role) = order.database_role() {
                let view = app.db.read().map_err(|error| app.failed(error))?;
                let catalog = view.catalog();
                let is_broken = catalog.broken_roles().iter().any(|broken| broken.name == role);
                if is_broken || !catalog.roles.iter().any(|one| one.name == role) {
                    let message = "the database has no role with this name that works";
                    return Err(Reply::error(Code::INVALID_REQUEST, message)
                        .hint("honk role shows the roles, and makes one"));
                }
            }
            let done = order.run(app.users.db()).map_err(|error| app.refused(&error))?;
            let done = serde_json::to_string(&done).map_err(|_| Reply::crashed())?;
            Ok(Reply::json(done))
        })
        .await
    }

    /// The answer to an error with the file of the users. Its path is only for the log.
    pub(super) fn refused(&self, error: &anyhow::Error) -> Reply {
        let text = format!("{error:#}");
        let is_file =
            error.chain().any(|one| one.is::<io::Error>() || one.is::<serde_json::Error>());
        if is_file || text.contains(&*self.users.db().to_string_lossy()) {
            log::error(&text);
            let message = "the server cannot use the file of its users, see its log";
            return Reply::error(Code::INTERNAL, message);
        }
        Reply::error(Code::INVALID_REQUEST, &text)
    }
}

/// The answer to a change of rights without a signature.
pub(super) fn only_signed() -> Reply {
    let message = "this change needs the signature of a person who is an admin";
    Reply::error(Code::FORBIDDEN, message).hint(
        "an app cannot do it. Use the honk command, on a computer that joined with honk login",
    )
}
