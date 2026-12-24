//! The addresses of the web server, and the form of an answer. Another address does not exist.

use hyper::body::Bytes;
use hyper::header::HeaderValue;
use hyper::{Method, StatusCode};
use tokio::sync::OwnedSemaphorePermit;

use super::pages::Page;

#[derive(Clone, Copy)]
pub enum Route {
    /// A file of the app, which has no data.
    Page(&'static Page),
    SignIn,
    /// The two steps of a page that loads again, see [`super::proofs`].
    Challenge,
    Resume,
    SignOut,
    /// Who is signed in.
    Me,
    ChangePassword,
    Describe,
    Query,
    Write,
    History,
}

/// All of them need the method `POST`, so no value is in an address and no link can start one.
pub const API: [(&str, Route); 10] = [
    ("/api/sign-in", Route::SignIn),
    ("/api/challenge", Route::Challenge),
    ("/api/resume", Route::Resume),
    ("/api/sign-out", Route::SignOut),
    ("/api/me", Route::Me),
    ("/api/password", Route::ChangePassword),
    ("/api/describe", Route::Describe),
    ("/api/query", Route::Query),
    ("/api/write", Route::Write),
    ("/api/history", Route::History),
];

impl Route {
    pub fn find(method: &Method, path: &str) -> Option<Self> {
        if method == Method::GET {
            return Page::find(path).map(Self::Page);
        }
        let route = API.iter().find(|(address, _)| *address == path);
        route.filter(|_| method == Method::POST).map(|(_, route)| *route)
    }

    /// The name for the log.
    pub fn name(self) -> &'static str {
        match self {
            Self::Page(_) => "page",
            Self::SignIn => "sign_in",
            Self::Challenge => "challenge",
            Self::Resume => "resume",
            Self::SignOut => "sign_out",
            Self::Me => "me",
            Self::ChangePassword => "password",
            Self::Describe => "describe",
            Self::Query => "query",
            Self::Write => "write",
            Self::History => "history",
        }
    }

    /// The most bytes of a request.
    pub fn most(self) -> usize {
        match self {
            Self::Write => 4 << 20,
            Self::Query | Self::History => 64 << 10,
            _ => 4 << 10,
        }
    }
}

/// An answer before it goes out.
pub struct Reply {
    pub status: StatusCode,
    pub kind: &'static str,
    pub body: Bytes,
    pub cookies: Vec<HeaderValue>,
    /// The number of seconds until the next try.
    pub wait: Option<u32>,
    /// The tag of a page, which the browser can keep. All other answers are not stored.
    pub tag: Option<&'static str>,
    /// The browser removes all that it stored for this address: keys and service workers.
    pub clears: bool,
    pub held: Option<OwnedSemaphorePermit>,
}

impl Reply {
    pub fn new(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Self {
        let (body, cookies) = (body.into(), Vec::new());
        Self { status, kind, body, cookies, wait: None, tag: None, clears: false, held: None }
    }

    pub fn json(body: &serde_json::Value) -> Self {
        Self::new(StatusCode::OK, "application/json", body.to_string())
    }

    pub fn error(status: StatusCode, message: &str) -> Self {
        let body = serde_json::json!({ "error": { "message": message } }).to_string();
        Self::new(status, "application/json", body)
    }

    /// The person can try again after some seconds.
    pub fn wait(seconds: u32, reason: &str) -> Self {
        let message = format!("{reason} Wait {seconds} seconds.");
        let reply = Self::error(StatusCode::TOO_MANY_REQUESTS, &message);
        Self { wait: Some(seconds), ..reply }
    }

    pub fn busy() -> Self {
        let message = "The server is busy. Try again in a few seconds.";
        Self { wait: Some(5), ..Self::error(StatusCode::SERVICE_UNAVAILABLE, message) }
    }

    pub fn signed_out() -> Self {
        Self::error(StatusCode::UNAUTHORIZED, "Sign in to continue.")
    }
}

/// The result of a step: a value, or the answer that ends the request.
pub type Step<T> = Result<T, Reply>;
