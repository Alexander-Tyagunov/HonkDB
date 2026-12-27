//! The addresses of the server, who can use them, and the form of an answer.

use std::time::Duration;

use hyper::body::Bytes;
use hyper::header::HeaderValue;
use hyper::{Method, StatusCode};

use super::errors::{Code, Problem};
use super::export::Lines;
use super::limits::Place;
use crate::users::Role;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Health,
    Ready,
    Metrics,
    Info,
    Describe,
    Schema,
    Rules,
    Query,
    Recall,
    Content,
    Export,
    Pattern,
    Write,
    Load,
    History,
    Backup,
    GetFile,
    PutFile,
    /// The live views.
    #[cfg(unix)]
    Views,
    /// Publishes, changes or stops one of them.
    #[cfg(unix)]
    ChangeViews,
    Mcp,
    /// A computer of a person joins with a one-time password.
    Join,
    /// Gives the computer of a person a value to sign.
    Sign,
    /// Gives the computer of a person new keys.
    Renew,
    Users,
    ChangeUsers,
}

impl Route {
    pub fn find(method: &Method, path: &str) -> Option<Self> {
        Some(match path {
            "/healthz" => Self::Health,
            "/readyz" => Self::Ready,
            "/metrics" => Self::Metrics,
            "/v1/info" => Self::Info,
            "/v1/describe" => Self::Describe,
            "/v1/schema" => Self::Schema,
            "/v1/rules" => Self::Rules,
            "/v1/query" => Self::Query,
            "/v1/recall" => Self::Recall,
            "/v1/content" => Self::Content,
            "/v1/export" => Self::Export,
            "/v1/pattern" => Self::Pattern,
            "/v1/write" => Self::Write,
            "/v1/load" => Self::Load,
            "/v1/history" => Self::History,
            "/v1/backup" => Self::Backup,
            "/v1/file" if method == Method::PUT => Self::PutFile,
            "/v1/file" => Self::GetFile,
            #[cfg(unix)]
            "/v1/views" if method == Method::POST => Self::ChangeViews,
            #[cfg(unix)]
            "/v1/views" => Self::Views,
            "/mcp" => Self::Mcp,
            "/v1/join" => Self::Join,
            "/v1/sign" => Self::Sign,
            "/v1/renew" => Self::Renew,
            "/v1/users" if method == Method::POST => Self::ChangeUsers,
            "/v1/users" => Self::Users,
            _ => return None,
        })
    }

    /// The name in the log and in the metrics, the method, and the role that a client needs.
    pub fn rules(self) -> (&'static str, Method, Option<Role>) {
        match self {
            Self::Health => ("healthz", Method::GET, None),
            Self::Ready => ("readyz", Method::GET, None),
            Self::Metrics => ("metrics", Method::GET, Some(Role::Backup)),
            Self::Info => ("info", Method::GET, Some(Role::Read)),
            Self::Describe => ("describe", Method::GET, Some(Role::Read)),
            Self::Schema => ("schema", Method::GET, Some(Role::Read)),
            Self::Rules => ("rules", Method::GET, Some(Role::Read)),
            Self::Query => ("query", Method::POST, Some(Role::Read)),
            Self::Recall => ("recall", Method::POST, Some(Role::Read)),
            Self::Content => ("content", Method::POST, Some(Role::Read)),
            Self::Export => ("export", Method::POST, Some(Role::Read)),
            Self::Pattern => ("pattern", Method::POST, Some(Role::Read)),
            Self::Write => ("write", Method::POST, Some(Role::Write)),
            Self::Load => ("load", Method::POST, Some(Role::Write)),
            // It has values that are not in the database any more, so a reader cannot see it.
            Self::History => ("history", Method::POST, Some(Role::Write)),
            Self::Backup => ("backup", Method::POST, Some(Role::Backup)),
            Self::GetFile => ("get_file", Method::GET, Some(Role::Read)),
            Self::PutFile => ("put_file", Method::PUT, Some(Role::Write)),
            #[cfg(unix)]
            Self::Views => ("views", Method::GET, Some(Role::Read)),
            // The token also needs the right to publish.
            #[cfg(unix)]
            Self::ChangeViews => ("change_views", Method::POST, Some(Role::Read)),
            // The server of the tools looks at the role again before a write.
            Self::Mcp => ("mcp", Method::POST, Some(Role::Read)),
            // Nobody knows the client before this, so it has its own checks.
            Self::Join => ("join", Method::POST, None),
            // Each person can do these two, also with the role backup.
            Self::Sign => ("sign", Method::POST, Some(Role::Read)),
            Self::Renew => ("renew", Method::POST, Some(Role::Read)),
            Self::Users => ("users", Method::GET, Some(Role::Admin)),
            Self::ChangeUsers => ("change_users", Method::POST, Some(Role::Admin)),
        }
    }

    pub fn has_body(self) -> bool {
        #[cfg(unix)]
        if self == Self::ChangeViews {
            return true;
        }
        matches!(
            self,
            Self::Query
                | Self::Recall
                | Self::Content
                | Self::Export
                | Self::Pattern
                | Self::Write
                | Self::Load
                | Self::History
                | Self::PutFile
                | Self::Mcp
                | Self::Renew
                | Self::ChangeUsers
        )
    }
}

/// An answer before it has its place in the memory for responses.
pub struct Reply {
    pub status: StatusCode,
    pub kind: HeaderValue,
    pub body: Bytes,
    pub extra: Box<Extra>,
}

/// What only some answers have.
#[derive(Default)]
pub struct Extra {
    /// It becomes the body.
    pub problem: Option<Problem>,
    /// For a file: the header with its name.
    pub file_name: Option<HeaderValue>,
    /// For a file: the SHA-256 of its content.
    pub file_hash: Option<HeaderValue>,
    /// The time for the header `Retry-After`.
    pub wait: Option<Duration>,
    pub memory: Memory,
    /// It is the answer to an earlier try of the same write.
    pub is_replay: bool,
    /// The body of an export, in place of `body`.
    pub lines: Option<Lines>,
}

/// The place of an answer in the memory.
#[derive(Default)]
pub enum Memory {
    /// It needs one, or the client gets "503 Service Unavailable".
    #[default]
    Needed,
    /// It has one.
    Has(Place),
    /// The database has saved a write. When there is no other place, the answer takes this one.
    Saved(Place),
}

impl Reply {
    pub fn new(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Self {
        let kind = HeaderValue::from_static(kind);
        Self { status, kind, body: body.into(), extra: Box::default() }
    }

    pub fn json(body: String) -> Self {
        Self::new(StatusCode::OK, "application/json", body)
    }

    pub fn text(body: impl Into<Bytes>) -> Self {
        Self::new(StatusCode::OK, "text/plain; charset=utf-8", body)
    }

    pub fn problem(problem: Problem) -> Self {
        let mut reply = Self::new(problem.code.1, "application/json", "");
        reply.extra.problem = Some(problem);
        reply
    }

    pub fn error(code: Code, message: &str) -> Self {
        Self::problem(Problem::new(code, message))
    }

    /// Removes the texts that can repeat a value of the client.
    pub fn without_values(mut self) -> Self {
        if let Some(problem) = &mut self.extra.problem {
            problem.detail = None;
        }
        self
    }

    /// Tells the client which line of its body is wrong.
    pub fn at(mut self, line: usize) -> Self {
        self.extra.problem = self.extra.problem.map(|problem| problem.at(line));
        self
    }

    /// Tells the client what to do. An earlier hint stays.
    pub fn hint(mut self, hint: &str) -> Self {
        if let Some(problem) = &mut self.extra.problem {
            problem.hint.get_or_insert_with(|| hint.to_owned());
        }
        self
    }

    pub fn wait(mut self, time: Duration) -> Self {
        self.extra.wait = Some(time);
        self
    }

    pub fn memory(mut self, memory: Memory) -> Self {
        self.extra.memory = memory;
        self
    }

    pub fn busy() -> Self {
        let message = "the server is busy, and nothing was saved: try again";
        Self::error(Code::BUSY, message).wait(Duration::from_secs(5))
    }

    /// The user lost a right or its key while the request ran. It gets no data of before.
    pub fn other_rights() -> Self {
        let message = "the rights of this user changed during the request: send it again";
        Self::error(Code::BUSY, message).wait(Duration::from_secs(1))
    }

    pub fn crashed() -> Self {
        Self::error(Code::INTERNAL, "the server has a defect, see its log")
    }
}

/// The result of a step: a value, or the answer that ends the request.
pub type Step<T> = Result<T, Reply>;
