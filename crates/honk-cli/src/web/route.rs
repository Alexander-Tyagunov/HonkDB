//! The addresses of the web server, and the form of an answer. Another address does not exist.

use hyper::body::Bytes;
use hyper::header::HeaderValue;
use hyper::{Method, StatusCode};

use super::api::JSON;
use super::content::{Download, Hold};
use super::pages::Page;
use super::sessions::End;

#[derive(Clone, Copy)]
pub enum Route {
    /// A file of the app, which has no data.
    Page(&'static Page),
    SignIn,
    /// Gives the code of the start page, and gets a session, see [`super::home`].
    Enter,
    /// Where the start page is.
    Home,
    /// The two steps of a page that loads again, see [`super::proofs`].
    Challenge,
    Resume,
    SignOut,
    /// Who is signed in.
    Me,
    ChangePassword,
    /// The password again, before an export.
    Confirm,
    Describe,
    /// The collections and fields as JSON.
    Schema,
    /// The changes of the structure that not every version of the database server can make.
    SchemaChanges,
    Query,
    /// Explains a pattern, and counts the values that fit. It changes nothing.
    Pattern,
    Write,
    History,
    /// Looks at an uploaded file, checks it, or saves its records.
    Import,
    /// All rows of a query as a file.
    Export,
    /// A plot that is ready to draw, or the files of a chart.
    Plot,
    /// The file of a record, as a picture or for a download.
    File,
    /// Saves, replaces or removes the file of a record.
    FileChange,
    /// The most bytes of a new file.
    Limits,
    /// The live views, and what a person does with them.
    Views,
    ChangeViews,
    /// The databases that the same command opened, see [`super::databases`].
    Databases,
}

/// All of them need the method `POST`, so no value is in an address and no link can start one.
pub const API: [(&str, Route); 25] = [
    ("/api/sign-in", Route::SignIn),
    ("/api/enter", Route::Enter),
    ("/api/home", Route::Home),
    ("/api/challenge", Route::Challenge),
    ("/api/resume", Route::Resume),
    ("/api/sign-out", Route::SignOut),
    ("/api/me", Route::Me),
    ("/api/password", Route::ChangePassword),
    ("/api/confirm", Route::Confirm),
    ("/api/describe", Route::Describe),
    ("/api/schema", Route::Schema),
    ("/api/schema-changes", Route::SchemaChanges),
    ("/api/query", Route::Query),
    ("/api/pattern", Route::Pattern),
    ("/api/write", Route::Write),
    ("/api/history", Route::History),
    ("/api/import", Route::Import),
    ("/api/export", Route::Export),
    ("/api/plot", Route::Plot),
    ("/api/file", Route::File),
    ("/api/file-change", Route::FileChange),
    ("/api/limits", Route::Limits),
    ("/api/views", Route::Views),
    ("/api/views-change", Route::ChangeViews),
    ("/api/databases", Route::Databases),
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
            Self::Enter => "enter",
            Self::Home => "home",
            Self::Challenge => "challenge",
            Self::Resume => "resume",
            Self::SignOut => "sign_out",
            Self::Me => "me",
            Self::ChangePassword => "password",
            Self::Confirm => "confirm",
            Self::Describe => "describe",
            Self::Schema => "schema",
            Self::SchemaChanges => "schema_changes",
            Self::Query => "query",
            Self::Pattern => "pattern",
            Self::Write => "write",
            Self::History => "history",
            Self::Import => "import",
            Self::Export => "export",
            Self::Plot => "plot",
            Self::File => "file",
            Self::FileChange => "file_change",
            Self::Limits => "limits",
            Self::Views => "views",
            Self::ChangeViews => "change_views",
            Self::Databases => "databases",
        }
    }

    /// The type of the body.
    pub fn accepts(self) -> &'static str {
        if let Self::Import | Self::FileChange = self { "application/octet-stream" } else { JSON }
    }

    /// The most bytes of a request.
    pub fn most(self) -> usize {
        match self {
            Self::Write => 4 << 20,
            Self::ChangeViews => 128 << 10,
            Self::Query | Self::Pattern | Self::History | Self::Export | Self::Plot => 64 << 10,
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
    pub wait: Option<u16>,
    /// The tag of a page, which the browser can keep. All other answers are not stored.
    pub tag: Option<&'static str>,
    /// The browser removes all that it stored for this address: keys and service workers.
    pub clears: bool,
    pub held: Option<Hold>,
    /// The body stops at the end of this session.
    pub end: Option<Box<End>>,
    /// This goes out in place of the body.
    pub file: Option<Box<Download>>,
    /// A browser never shows it as a page. A `file` always has this protection.
    pub is_attachment: bool,
}

impl Reply {
    pub fn new(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Self {
        let (body, cookies) = (body.into(), Vec::new());
        Self {
            status,
            kind,
            body,
            cookies,
            wait: None,
            tag: None,
            clears: false,
            held: None,
            end: None,
            file: None,
            is_attachment: false,
        }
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
        Self { wait: Some(seconds.try_into().unwrap_or(u16::MAX)), ..reply }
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
