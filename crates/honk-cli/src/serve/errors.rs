//! The errors of the API: a code for programs, a status, and a message for people.
//!
//! The list of codes is a part of the contract in `docs/api`. A message has no values of records.
//! They are in `detail`, and only when the request asks for them.

use std::num::NonZeroU32;

use honk_core::{ErrorCode, InputError, cut, write_json_text};
use hyper::StatusCode;
use hyper::header::HeaderValue;
use serde::de::DeserializeOwned;

use super::route::{Reply, Step};
use crate::changes::NULL_EXPECTED;
use crate::names;

/// A client that sends this header with `yes` gets the values of an error in `detail`.
pub const WITH_VALUES: &str = "honk-error-values";
/// The most bytes of the part of an error text that says what the library expected.
const MAX_TEXT: usize = 4096;

/// The name of an error and its status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code(pub &'static str, pub StatusCode);

impl Code {
    pub const INVALID_REQUEST: Self = Self("invalid_request", StatusCode::BAD_REQUEST);
    pub const UNAUTHORIZED: Self = Self("unauthorized", StatusCode::UNAUTHORIZED);
    pub const FORBIDDEN: Self = Self("forbidden", StatusCode::FORBIDDEN);
    pub const NOT_FOUND: Self = Self("not_found", StatusCode::NOT_FOUND);
    pub const METHOD: Self = Self("method_not_allowed", StatusCode::METHOD_NOT_ALLOWED);
    pub const REQUEST_TIMEOUT: Self = Self("request_timeout", StatusCode::REQUEST_TIMEOUT);
    pub const REQUEST_TOO_LARGE: Self = Self("request_too_large", StatusCode::PAYLOAD_TOO_LARGE);
    pub const WRONG_HOST: Self = Self("wrong_host", StatusCode::MISDIRECTED_REQUEST);
    pub const RESULT_TOO_LARGE: Self = Self("result_too_large", StatusCode::UNPROCESSABLE_ENTITY);
    pub const RATE_LIMITED: Self = Self("rate_limited", StatusCode::TOO_MANY_REQUESTS);
    pub const BACKUP_RUNNING: Self = Self("backup_running", StatusCode::CONFLICT);
    pub const ALREADY_USED: Self = Self("already_used", StatusCode::CONFLICT);
    pub const ROLE_IN_USE: Self = Self("role_in_use", StatusCode::CONFLICT);
    pub const WRONG_SIGNATURE: Self = Self("wrong_signature", StatusCode::FORBIDDEN);
    pub const KEY_REUSED: Self = Self("key_reused", StatusCode::CONFLICT);
    pub const NO_BACKUP_DIR: Self = Self("no_backup_dir", StatusCode::CONFLICT);
    #[cfg(unix)]
    pub const NO_VIEWS: Self = Self("no_views", StatusCode::CONFLICT);
    pub const DISK_FULL: Self = Self("disk_full", StatusCode::INSUFFICIENT_STORAGE);
    pub const INTERNAL: Self = Self("internal", StatusCode::INTERNAL_SERVER_ERROR);
    pub const BUSY: Self = Self("busy", StatusCode::SERVICE_UNAVAILABLE);

    /// The code of a problem that the engine found.
    pub fn of(error: &InputError) -> Self {
        let status = match error.code {
            ErrorCode::NotAllowed | ErrorCode::OwnerOnly => StatusCode::FORBIDDEN,
            ErrorCode::RecordNotFound | ErrorCode::NoContent => StatusCode::NOT_FOUND,
            ErrorCode::IdExists
            | ErrorCode::NotUnique
            | ErrorCode::BrokenLink
            | ErrorCode::RecordChanged
            | ErrorCode::RolesCanUse
            | ErrorCode::NameRetired
            | ErrorCode::NoteExists
            | ErrorCode::ContentExists
            | ErrorCode::ContentIsOld
            | ErrorCode::SavedAnswerUnavailable => StatusCode::CONFLICT,
            ErrorCode::Required
            | ErrorCode::CheckFailed
            | ErrorCode::QueryTooLarge
            | ErrorCode::QueryTimeout
            | ErrorCode::WriteTooLarge
            | ErrorCode::TooManyRenames => StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::Canceled => StatusCode::REQUEST_TIMEOUT,
            // With InvalidInput, InvalidValue, UnknownName and SameName.
            _ => StatusCode::BAD_REQUEST,
        };
        Self(error.code_name(), status)
    }
}

/// The parts of an error in JSON.
#[derive(Debug)]
pub struct Problem {
    pub code: Code,
    message: String,
    pub hint: Option<String>,
    position: Option<NonZeroU32>,
    span: Option<std::ops::Range<usize>>,
    /// The message with the values, when it is another one.
    pub detail: Option<String>,
}

impl Problem {
    pub fn new(code: Code, message: &str) -> Self {
        Self {
            code,
            message: message.to_owned(),
            hint: None,
            position: None,
            span: None,
            detail: None,
        }
    }

    pub fn of(error: InputError) -> Self {
        let code = Code::of(&error);
        let message = error.public_message().to_owned();
        let detail = (message != error.message).then_some(error.message);
        let InputError { hint, span, position, .. } = error;
        Self { code, message, hint, position, span, detail }
    }

    /// Adds the number of the change or of the line, starting with 1.
    pub fn at(mut self, position: usize) -> Self {
        self.position = u32::try_from(position).ok().and_then(NonZeroU32::new);
        self
    }

    /// The problem is in the address or in the headers.
    pub fn of_head(error: InputError) -> Self {
        Self { code: Code::INVALID_REQUEST, ..Self::of(error) }
    }

    pub fn json(&self, with_values: bool) -> String {
        let mut out = format!("{{\"error\":{{\"code\":\"{}\"", self.code.0);
        let detail = self.detail.as_ref().filter(|_| with_values);
        let texts = [("message", Some(&self.message)), ("hint", self.hint.as_ref())];
        for (name, text) in texts.into_iter().chain([("detail", detail)]) {
            if let Some(text) = text {
                out.push_str(&format!(",\"{name}\":"));
                write_json_text(text, &mut out);
            }
        }
        if let Some(span) = &self.span {
            out.push_str(&format!(",\"start\":{},\"end\":{}", span.start, span.end));
        }
        if let Some(position) = self.position {
            out.push_str(&format!(",\"position\":{position}"));
        }
        out.push_str("}}");
        out
    }
}

/// Looks at the body of a request before a part of the server builds something from it. Returns the
/// number of its values.
pub fn check(body: &[u8]) -> Step<usize> {
    names::check(body).map_err(|error| {
        if names::is_too_large(&error) { too_many(&error.to_string()) } else { wrong(&error) }
    })
}

/// The same for a server where one request can have only `most` values.
pub fn check_request(body: &[u8], most: usize) -> Step<usize> {
    let values = check(body)?;
    if values > most {
        let why = format!("too many values: one request to this server can have {most}");
        return Err(too_many(&why));
    }
    Ok(values)
}

/// The same for a message to `/mcp`, which can have fewer values.
pub fn check_agent(body: &[u8]) -> Step<usize> {
    let values = check(body)?;
    if values > names::MAX_AGENT_VALUES {
        let max = names::MAX_AGENT_VALUES;
        return Err(too_many(&format!("too many values: one message to /mcp can have {max}")));
    }
    Ok(values)
}

fn too_many(why: &str) -> Reply {
    Reply::error(Code::REQUEST_TOO_LARGE, &format!("the request has {why}"))
        .hint("send the parts in more than one request")
}

/// Reads a body after [`check`].
pub fn parse<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|error| wrong(&error))
}

/// The text of the library can repeat a value of the client, so an error has only the texts that
/// name a part of the request.
pub fn wrong(error: &serde_json::Error) -> Reply {
    let text = short(&error.to_string());
    let is_name = [
        names::REPEATED,
        "more than",
        "unknown field",
        "missing field",
        "duplicate field",
        "unknown variant",
        NULL_EXPECTED,
    ]
    .iter()
    .any(|start| text.starts_with(start));
    let message = if is_name {
        format!("the request is not valid: {text}")
    } else if error.is_data() {
        let place = place(error);
        format!("a part of the request has the wrong type{place}")
    } else {
        format!("the request is not valid JSON{}", place(error))
    };
    let mut problem = Problem::new(Code::INVALID_REQUEST, &message);
    problem.detail = (!is_name).then_some(text);
    Reply::problem(problem)
}

/// Cuts a long name or value in a text of the library, and keeps what the library expected.
fn short(text: &str) -> String {
    const EXPECTED: &str = ", expected ";
    match text.rsplit_once(EXPECTED) {
        // A name of the client can have the same word, so this part has a limit too.
        Some((found, expected)) if expected.len() <= MAX_TEXT => {
            format!("{}{EXPECTED}{expected}", cut(found))
        }
        _ if text.len() <= MAX_TEXT => text.to_owned(),
        _ => cut(text).into_owned(),
    }
}

/// Some errors have no place.
fn place(error: &serde_json::Error) -> String {
    match error.line() {
        0 => String::new(),
        line => format!(", at line {line} column {}", error.column()),
    }
}

/// `true` when the client asks for the values.
pub fn wants_values(headers: &hyper::HeaderMap<HeaderValue>) -> bool {
    headers.get(WITH_VALUES).is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"yes"))
}
