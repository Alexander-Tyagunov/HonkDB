//! The addresses of the server, who can use them, and the form of an answer.

use hyper::body::Bytes;
use hyper::header::HeaderValue;
use hyper::{Method, StatusCode};
use tokio::sync::OwnedSemaphorePermit;

use crate::token::Role;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Health,
    Ready,
    Metrics,
    Describe,
    Query,
    Write,
    History,
    Backup,
    GetFile,
    PutFile,
    Mcp,
}

impl Route {
    pub fn find(method: &Method, path: &str) -> Option<Self> {
        Some(match path {
            "/healthz" => Self::Health,
            "/readyz" => Self::Ready,
            "/metrics" => Self::Metrics,
            "/v1/describe" => Self::Describe,
            "/v1/query" => Self::Query,
            "/v1/write" => Self::Write,
            "/v1/history" => Self::History,
            "/v1/backup" => Self::Backup,
            "/v1/file" if method == Method::PUT => Self::PutFile,
            "/v1/file" => Self::GetFile,
            "/mcp" => Self::Mcp,
            _ => return None,
        })
    }

    /// The name in the log and in the metrics, the method, and the role that a client needs.
    pub fn rules(self) -> (&'static str, Method, Option<Role>) {
        match self {
            Self::Health => ("healthz", Method::GET, None),
            Self::Ready => ("readyz", Method::GET, None),
            Self::Metrics => ("metrics", Method::GET, Some(Role::Admin)),
            Self::Describe => ("describe", Method::GET, Some(Role::Read)),
            Self::Query => ("query", Method::POST, Some(Role::Read)),
            Self::Write => ("write", Method::POST, Some(Role::Write)),
            // It has values that are not in the database any more, so a reader cannot see it.
            Self::History => ("history", Method::POST, Some(Role::Write)),
            Self::Backup => ("backup", Method::POST, Some(Role::Admin)),
            Self::GetFile => ("get_file", Method::GET, Some(Role::Read)),
            Self::PutFile => ("put_file", Method::PUT, Some(Role::Write)),
            // The server of the tools looks at the role again before a write.
            Self::Mcp => ("mcp", Method::POST, Some(Role::Read)),
        }
    }
}

/// An answer before it has its place in the memory for responses.
pub struct Reply {
    pub status: StatusCode,
    pub kind: HeaderValue,
    pub body: Bytes,
    /// For a file: the header with its name, and its place, which it has until the client has it.
    pub file: Option<Box<(HeaderValue, OwnedSemaphorePermit)>>,
}

impl Reply {
    pub fn new(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Self {
        Self { status, kind: HeaderValue::from_static(kind), body: body.into(), file: None }
    }

    pub fn json(body: String) -> Self {
        Self::new(StatusCode::OK, "application/json", body)
    }

    pub fn text(body: impl Into<Bytes>) -> Self {
        Self::new(StatusCode::OK, "text/plain; charset=utf-8", body)
    }

    pub fn error(status: StatusCode, message: &str) -> Self {
        let body = serde_json::json!({ "error": { "message": message } }).to_string();
        Self::new(status, "application/json", body)
    }

    pub fn busy() -> Self {
        Self::error(StatusCode::SERVICE_UNAVAILABLE, "the server is busy, try again")
    }

    pub fn crashed() -> Self {
        let message = "the server has a defect, see its log";
        Self::error(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

/// The result of a step: a value, or the answer that ends the request.
pub type Step<T> = Result<T, Reply>;
