//! The role of a client in the database, before the server uses the body of its request.
//!
//! A client whose role is gone or does not work gets one fixed error at each address. Only one more
//! thing can be in the answer: a write with a key that is saved already. The client must learn it, or it
//! sends the write again with another key.

use std::sync::Arc;
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::StatusCode;
use hyper::body::{Body, Incoming};
use lobster_core::{Access, Known, RequestKey};
use tokio::time::{Instant, timeout_at};

use super::api::App;
use super::load::{IDLE, PER_SECOND, TIME};
use super::repeat::Key;
use super::route::{Reply, Route, Step};
use crate::changes;

/// Refuses a client whose role is gone or does not work. The work of the request looks again at the
/// role. The body stays in `slot` when the server does not take all of it.
pub async fn check(
    app: &Arc<App>,
    route: Route,
    access: Option<Access>,
    key: Option<&Key>,
    slot: &mut Option<Incoming>,
) -> Step<()> {
    let Some(access) = access.map(Arc::new) else { return Ok(()) };
    let role = Arc::clone(&access);
    let checked = blocking(app, move |app| {
        let view = app.db.read().map_err(|error| app.failed(error))?;
        view.catalog().check_access(&role).map_err(|error| app.failed(error.into()))
    });
    let Err(refused) = checked.await else { return Ok(()) };
    let Some(key) = key.filter(|_| refused.status == StatusCode::FORBIDDEN) else {
        return Err(refused);
    };
    // The same steps for both kinds of a role, so the time tells nothing about the kind. An error in
    // the body gives no answer of its own.
    let Some(request) = read(app, route, key, slot).await else { return Err(refused) };
    let is_saved = blocking(app, move |app| Ok(is_saved(app, &access, &request)));
    match is_saved.await {
        Ok(true) => Err(app.failed(changes::answer_unavailable().into())),
        _ => Err(refused),
    }
}

async fn blocking<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&App) -> Step<T> + Send + 'static,
) -> Step<T> {
    let app = Arc::clone(app);
    let task = tokio::task::spawn_blocking(move || work(&app));
    task.await.unwrap_or_else(|_| Err(Reply::crashed()))
}

/// Returns `true` when the write is saved and the owner removed the role. A role that is there but does
/// not work gives `false`.
fn is_saved(app: &App, access: &Access, request: &RequestKey) -> bool {
    let is_saved = app.db.read().and_then(|view| {
        let known = view.known(request, app.clock.now())?;
        Ok(matches!(known, Known::Saved(_)) && !changes::has_role(view.catalog(), access))
    });
    is_saved.unwrap_or_else(|error| {
        // The log gets the error, and the client gets the fixed one.
        drop(app.failed(error));
        false
    })
}

/// Reads the body only for its hash, so it needs no memory and nothing looks at its text.
async fn read(
    app: &App,
    route: Route,
    key: &Key,
    slot: &mut Option<Incoming>,
) -> Option<RequestKey> {
    let body = slot.as_mut()?;
    let max = match route {
        Route::Load => app.limits.load_bytes,
        _ => app.limits.request_bytes,
    };
    if body.size_hint().lower() > max as u64 {
        return None;
    }
    let mut hashing = key.start(route);
    let mut len = 0;
    let end = Instant::now() + TIME;
    let mut idle_end = Instant::now() + IDLE;
    loop {
        let more = Duration::from_secs((len / PER_SECOND) as u64);
        let frame = timeout_at(idle_end.min(end + more), body.frame()).await.ok()?;
        let Some(frame) = frame else { break };
        let Ok(data) = frame.ok()?.into_data() else { continue };
        if data.is_empty() {
            continue;
        }
        len += data.len();
        if len > max {
            return None;
        }
        hashing.add(&data);
        idle_end = Instant::now() + IDLE;
    }
    *slot = None;
    Some(hashing.end())
}
