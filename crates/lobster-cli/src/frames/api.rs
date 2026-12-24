//! The requests of the program for frames. There is no address for administration.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode, Version};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::clock::Moment;
use super::definition::{Definition, Folder, Id, KEY_START, hash_of};
use super::page;
use super::passes::{PASS_TIME, Passes, SESSION_TIME, Swap, Use};
use super::results::{Nothing, Results};
use super::watch::Watch;
use crate::log;
use crate::names;
use crate::serve::guard::Bucket;
use crate::serve::held::Held;
use crate::web::api::{JSON, body_of};
use crate::web::content::Content;
use crate::web::listen::Service;
use crate::web::memory::Memory;
use crate::web::places::Place;
use crate::web::route::{Reply, Step};

/// No other program of LobsterDB uses this name. A browser shares cookies between the ports of one
/// name, so the web app and the frames need different ones.
const NAME: &str = "frames.localhost";
const MOST_BYTES: usize = 4 << 10;
/// Requests without a session, from all together.
const BURST: f64 = 100.0;
const PER_SECOND: f64 = 50.0;
/// The same text for an unknown, a stopped and an ended frame, and for a wrong pass or key.
const REFUSED: &str = "This chart is not available.";

const SERVICE_WORKER: HeaderName = HeaderName::from_static("service-worker");
const FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

#[derive(Clone, Copy, PartialEq)]
enum Route<'a> {
    Page(&'a str),
    Script,
    Style,
    /// The server of the website swaps its key for a pass.
    Pass,
    /// The page swaps a pass for a session.
    Session,
    Data,
    /// The page asks if it may still show what it has.
    Check,
}

impl<'a> Route<'a> {
    fn find(method: &Method, path: &'a str) -> Option<Self> {
        match (method, path) {
            (&Method::GET, "/frame.js") => Some(Self::Script),
            (&Method::GET, "/frame.css") => Some(Self::Style),
            (&Method::GET, path) => path.strip_prefix("/frame/").map(Self::Page),
            (&Method::POST, "/pass") => Some(Self::Pass),
            (&Method::POST, "/session") => Some(Self::Session),
            (&Method::POST, "/data") => Some(Self::Data),
            (&Method::POST, "/check") => Some(Self::Check),
            _ => None,
        }
    }
}

pub struct App {
    folder: Folder,
    /// The name and the port, as a browser sends them.
    host: String,
    pub passes: Passes,
    pub results: Arc<Results>,
    memory: Arc<Memory>,
    strangers: Mutex<Bucket>,
    pub watch: Watch,
}

fn refused() -> Reply {
    Reply::error(StatusCode::FORBIDDEN, REFUSED)
}

fn nothing(nothing: Nothing) -> Reply {
    match nothing {
        Nothing::Refused => refused(),
        Nothing::Later | Nothing::Old => Reply::busy(),
    }
}

/// The value of a header that must be there exactly one time.
fn one<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn secret(headers: &HeaderMap) -> Option<&str> {
    one(headers, &header::AUTHORIZATION)?.strip_prefix("Bearer ")
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    let wrong = || Reply::error(StatusCode::BAD_REQUEST, "The request has a wrong form.");
    names::check(body).map_err(|_| wrong())?;
    serde_json::from_slice(body).map_err(|_| wrong())
}

fn read_id(text: &str) -> Step<Id> {
    Id::read(text).ok_or_else(refused)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForFrame {
    frame: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForCheck {
    frame: String,
    /// The number of the result that the page shows.
    result: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForSession {
    frame: String,
    pass: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForData {
    frame: String,
    width: f64,
    height: f64,
}

/// An answer, and the website that can show it when it is a page.
struct Full {
    reply: Reply,
    website: Option<String>,
}

impl From<Reply> for Full {
    fn from(reply: Reply) -> Self {
        Self { reply, website: None }
    }
}

impl App {
    pub fn new(folder: Folder, port: u16, memory: Memory) -> Self {
        let memory = Arc::new(memory);
        Self {
            results: Arc::new(Results::new(folder.clone(), Arc::clone(&memory))),
            folder,
            host: format!("{NAME}:{port}"),
            passes: Passes::default(),
            memory,
            strangers: Mutex::new(Bucket::new(BURST, Moment::now().steady)),
            watch: Watch::default(),
        }
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.host)
    }

    /// Reads the definition, which each request does. A frame that is stopped, ended or not readable
    /// loses all that is in the memory.
    fn definition(&self, id: &Id) -> Option<Definition> {
        let found = self.folder.live(id).unwrap_or_else(|error| {
            self.watch.cannot_read(&error);
            None
        });
        if found.is_none() {
            self.passes.end(id);
            self.results.end(id);
        }
        found
    }

    /// Ends the passes and sessions of stopped frames that nobody asks for.
    pub fn end_stopped(&self) {
        for id in self.passes.frames() {
            self.definition(&id);
        }
    }

    /// Refuses a request that does not come from where it must come.
    fn check(&self, parts: &Parts, route: Route<'_>) -> Step<()> {
        if parts.method == Method::GET {
            return Ok(());
        }
        let headers = &parts.headers;
        let has_site = headers.contains_key(FETCH_SITE);
        if route == Route::Pass {
            if headers.contains_key(header::ORIGIN) || has_site {
                let message = "This request comes from a browser. The key of a frame belongs only on \
                               the server of the website. Replace this key now: lobster frames \
                               replace-key";
                return Err(Reply::error(StatusCode::FORBIDDEN, message));
            }
        } else {
            let is_ours = one(headers, &header::ORIGIN) == Some(self.origin().as_str());
            if !is_ours || (has_site && one(headers, &FETCH_SITE) != Some("same-origin")) {
                return Err(refused());
            }
        }
        if one(headers, &header::CONTENT_TYPE) != Some(JSON) {
            let message = "Send the type application/json.";
            return Err(Reply::error(StatusCode::UNSUPPORTED_MEDIA_TYPE, message));
        }
        Ok(())
    }

    async fn run(&self, place: &Arc<Place>, request: Request<Incoming>) -> Step<Full> {
        let (parts, body) = request.into_parts();
        // A name that points to this address must not make another page to our page.
        if one(&parts.headers, &header::HOST) != Some(self.host.as_str())
            || parts.uri.authority().is_some()
            || parts.version != Version::HTTP_11
        {
            return Err(Reply::error(StatusCode::MISDIRECTED_REQUEST, "Nothing is here."));
        }
        let route = Route::find(&parts.method, parts.uri.path());
        let has_query = parts.uri.query().is_some();
        let has_worker = parts.headers.contains_key(SERVICE_WORKER);
        let Some(route) = route.filter(|_| !has_query && !has_worker) else {
            return Ok(page::nothing().into());
        };
        self.check(&parts, route)?;
        let file = |kind, content: &'static str| Reply::new(StatusCode::OK, kind, content);
        let body = body_of(&self.memory, MOST_BYTES, body);
        match route {
            Route::Script => Ok(file("text/javascript; charset=utf-8", page::script()).into()),
            Route::Style => Ok(file("text/css; charset=utf-8", page::style()).into()),
            Route::Page(id) => {
                self.take()?;
                let found = Id::read(id).and_then(|id| self.definition(&id));
                Ok(found.map_or_else(
                    || page::nothing().into(),
                    |found| Full { reply: page::frame(), website: Some(found.website) },
                ))
            }
            Route::Pass => {
                self.take()?;
                Ok(self.pass(&parts.headers, &body.await?)?.into())
            }
            Route::Session => {
                self.take()?;
                Ok(self.session(&body.await?)?.into())
            }
            Route::Data => {
                let job: ForData = read(&body.await?)?;
                let size = (job.width, job.height);
                Ok(self.data(&parts.headers, place, &read_id(&job.frame)?, size).await?.into())
            }
            Route::Check => {
                let job: ForCheck = read(&body.await?)?;
                let id = read_id(&job.frame)?;
                let definition = self.signed(&parts.headers, place, &id)?;
                let is_old = match self.results.allows(&id, &definition, job.result) {
                    Ok(()) => false,
                    Err(Nothing::Old) => true,
                    Err(other) => return Err(nothing(other)),
                };
                Ok(Reply::json(&json!({ "is_old": is_old })).into())
            }
        }
    }

    /// Requests without a session share one limit.
    fn take(&self) -> Step<()> {
        let mut bucket = self.strangers.lock().unwrap_or_else(PoisonError::into_inner);
        bucket.take(BURST, PER_SECOND, Moment::now().steady).map_err(|_| Reply::busy())
    }

    fn pass(&self, headers: &HeaderMap, body: &[u8]) -> Step<Reply> {
        let job: ForFrame = read(body)?;
        let id = read_id(&job.frame)?;
        let definition = self.definition(&id).ok_or_else(refused)?;
        let key = secret(headers).and_then(|key| hash_of(KEY_START, key)).ok_or_else(refused)?;
        // Both are hashes of 256 random bits, so the time of this comparison tells nothing.
        if key != definition.key_sha256 {
            return Err(refused());
        }
        let pass = self.passes.issue(&id, &definition, Moment::now()).map_err(|_| Reply::busy())?;
        let pass = pass.ok_or_else(Reply::busy)?;
        self.watch.count_pass(&id);
        let address = format!("{}/frame/{id}#{}", self.origin(), *pass);
        Ok(Reply::json(&json!({ "address": address, "seconds": PASS_TIME.as_secs() })))
    }

    fn session(&self, body: &[u8]) -> Step<Reply> {
        let job: ForSession = read(body)?;
        let id = read_id(&job.frame)?;
        let definition = self.definition(&id).ok_or_else(refused)?;
        let swap = self.passes.swap(&id, &definition, &job.pass, Moment::now());
        match swap.map_err(|_| Reply::busy())? {
            Swap::Session(session) => {
                Ok(Reply::json(&json!({ "session": *session, "seconds": SESSION_TIME.as_secs() })))
            }
            Swap::Refused => Err(refused()),
            Swap::Full => Err(Reply::busy()),
        }
    }

    /// The definition for a request with a session.
    fn signed(&self, headers: &HeaderMap, place: &Place, id: &Id) -> Step<Definition> {
        let definition = self.definition(id).ok_or_else(refused)?;
        let session = secret(headers).ok_or_else(refused)?;
        match self.passes.check(id, &definition, session, Moment::now()) {
            Use::Good => {
                place.is_signed_in();
                Ok(definition)
            }
            Use::Refused => Err(refused()),
            Use::Wait(time) => {
                let seconds = time.as_secs().saturating_add(1);
                Err(Reply::wait(seconds.try_into().unwrap_or(u32::MAX), "Too many requests."))
            }
        }
    }

    async fn data(
        &self,
        headers: &HeaderMap,
        place: &Arc<Place>,
        id: &Id,
        size: (f64, f64),
    ) -> Step<Reply> {
        let definition = self.signed(headers, place, id)?;
        let found = self.results.get(id, &definition).await.map_err(nothing)?;
        let next = found.next.max(Duration::from_secs(1)).as_secs();
        let body = found.drawn.answer(size, found.number, next);
        let held = self.memory.answer(body.len()).await.ok_or_else(Reply::busy)?;
        // The query and the place in the memory can take some time.
        if self.definition(id).is_none_or(|now| now.version != definition.version) {
            return Err(refused());
        }
        self.results.allows(id, &definition, found.number).map_err(nothing)?;
        Ok(Reply { held: Some(held), ..Reply::new(StatusCode::OK, JSON, body) })
    }
}

impl Service for App {
    async fn answer(
        self: Arc<Self>,
        _: IpAddr,
        place: Arc<Place>,
        request: Request<Incoming>,
    ) -> Response<Content> {
        let full = self.run(&place, request).await.unwrap_or_else(Full::from);
        let Full { reply, website } = full;
        let mut response = Response::new(Content::Held(Held::new(reply.body, reply.held)));
        *response.status_mut() = reply.status;
        let headers = response.headers_mut();
        protect(headers, website.as_deref());
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(reply.kind));
        if let Some(seconds) = reply.wait {
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }

    fn end_all(&self) {
        self.passes.end_all();
        self.results.end_all();
        log::line(&json!({ "event": "all_sessions_ended" }));
    }
}

/// Says what a browser may do with an answer. Only a page of a frame has a website, and no other
/// website can show it.
fn protect(headers: &mut HeaderMap, website: Option<&str>) {
    let policy = |around: &str| {
        HeaderValue::from_str(&format!(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors {around}"
        ))
    };
    // The definition has only an address that this program wrote, so it is always a good value.
    let own = website.and_then(|website| policy(website).ok());
    let has_website = own.is_some();
    if let Some(policy) = own.or_else(|| policy("'none'").ok()) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    if !has_website {
        // This header cannot name a website, so a page of a frame does not have it.
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        let name = HeaderName::from_static("cross-origin-resource-policy");
        headers.insert(name, HeaderValue::from_static("same-origin"));
    }
    for (name, value) in PROTECTION {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
}

const PROTECTION: [(&str, &str); 4] = [
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    (
        "permissions-policy",
        "accelerometer=(), autoplay=(), bluetooth=(), browsing-topics=(), camera=(), \
         clipboard-read=(), clipboard-write=(), display-capture=(), encrypted-media=(), \
         fullscreen=(), gamepad=(), geolocation=(), gyroscope=(), hid=(), idle-detection=(), \
         local-fonts=(), magnetometer=(), microphone=(), midi=(), payment=(), \
         picture-in-picture=(), publickey-credentials-create=(), publickey-credentials-get=(), \
         screen-wake-lock=(), serial=(), storage-access=(), usb=(), web-share=(), \
         window-management=(), xr-spatial-tracking=()",
    ),
];
