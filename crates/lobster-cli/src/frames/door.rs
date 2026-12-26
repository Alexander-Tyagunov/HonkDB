//! The private socket where the server of a website swaps its key for a pass.
//!
//! A key never goes to the port. Any program of this computer can take the port while this program
//! does not run, and it would get the key with the next request. The socket is in the folder of the
//! frames, which only its owner can open, and [`crate::serve::socket`] checks the folder and the user
//! at the other end. So the server of the website must run as the same user.

use std::sync::Arc;

use hyper::body::Incoming;
use hyper::header;
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode, Version};
use serde::Deserialize;
use serde_json::json;

use super::api::{
    App, FETCH_SITE, MOST_BYTES, check_type, read, read_id, refused, response, secret,
};
use super::clock::Moment;
use super::definition::{KEY_START, hash_of};
use super::passes::PASS_TIME;
use crate::serve::guard::is_socket_host;
use crate::web::api::body_of;
use crate::web::content::Content;
use crate::web::route::{Reply, Step};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForPass {
    frame: String,
}

/// Answers one request at the socket. `POST /pass` is the only one.
pub async fn answer(app: Arc<App>, request: Request<Incoming>) -> Response<Content> {
    response(pass(&app, request).await.unwrap_or_else(|reply| reply), None)
}

async fn pass(app: &App, request: Request<Incoming>) -> Step<Reply> {
    let (parts, body) = request.into_parts();
    check(&parts)?;
    app.limits.keys.take()?;
    let job: ForPass = read(&body_of(&app.memory, MOST_BYTES, body).await?)?;
    let id = read_id(&job.frame)?;
    let definition = app.definition(&id).ok_or_else(refused)?;
    let key = secret(&parts.headers).and_then(|key| hash_of(KEY_START, key));
    // Both are hashes of 256 random bits, so the time of this comparison tells nothing.
    if key.ok_or_else(refused)? != definition.key_sha256 {
        return Err(refused());
    }
    let pass = app.passes.issue(&id, &definition, Moment::now()).map_err(|_| Reply::busy())?;
    let pass = pass.ok_or_else(Reply::busy)?;
    app.watch.count_pass(&id);
    let address = format!("{}/frame/{id}#{}", app.origin(), *pass);
    Ok(Reply::json(&json!({ "address": address, "seconds": PASS_TIME.as_secs() })))
}

fn check(parts: &Parts) -> Step<()> {
    let Parts { method, uri, version, headers, .. } = parts;
    if !is_socket_host(uri, headers) || *version != Version::HTTP_11 {
        return Err(Reply::error(StatusCode::MISDIRECTED_REQUEST, "Nothing is here."));
    }
    if method != Method::POST || uri.path() != "/pass" || uri.query().is_some() {
        return Err(Reply::error(StatusCode::NOT_FOUND, "Nothing is here."));
    }
    // A browser cannot open the socket itself, but a server can pass its requests on.
    if headers.contains_key(header::ORIGIN) || headers.contains_key(FETCH_SITE) {
        let message = "This request comes from a browser. The key of a frame belongs only on the \
                       server of the website. Replace this key now: lobster frames replace-key";
        return Err(Reply::error(StatusCode::FORBIDDEN, message));
    }
    check_type(headers)
}
