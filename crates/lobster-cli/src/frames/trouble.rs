//! Why a frame has no numbers, and how much work the failure was.

use std::{fmt, io};

use anyhow::anyhow;
use hyper::StatusCode;
use lobster_core::{ErrorCode, InputError};
use serde_json::Value as Json;

use super::pause::Cost;

/// Why there is no answer. The texts are for the owner, and never for a page.
#[derive(Debug)]
pub enum Trouble {
    /// The frame must show nothing: the token or the query is refused, or the answer is not whole.
    Refused(anyhow::Error),
    /// Nobody answered, or the server is busy. A later try can work.
    Later(anyhow::Error),
}

/// The error of a try that was much work for the database server or for this program. The next try
/// is probably as much work.
#[derive(Debug)]
pub struct Costly(pub String);

impl fmt::Display for Costly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Costly {}

impl Trouble {
    pub fn cost(&self) -> Cost {
        let (Self::Refused(error) | Self::Later(error)) = self;
        if error.is::<Costly>() { Cost::Large } else { Cost::Small }
    }

    /// The data does not fit the frame. When there is too much of it, the program knows this only
    /// after the complete reading.
    pub fn of_input(error: InputError) -> Self {
        let is_costly = error.code == ErrorCode::QueryTooLarge;
        Self::Refused(if is_costly { Costly(error.to_string()).into() } else { error.into() })
    }

    /// An answer of the database server that has no data.
    pub fn of_answer(status: StatusCode, body: &[u8]) -> Self {
        if [StatusCode::TOO_MANY_REQUESTS, StatusCode::SERVICE_UNAVAILABLE].contains(&status) {
            return Self::Later(anyhow!("the database server is busy ({status})"));
        }
        let body: Option<Json> = serde_json::from_slice(body).ok();
        let part = |name: &str| body.as_ref().and_then(|body| body["error"][name].as_str());
        let reason = part("message").map(|text| format!(": {text}")).unwrap_or_default();
        let text = format!("the database server refused it ({status}){reason}");
        // The last one is a code of the API, and not of the engine.
        let costly =
            [ErrorCode::QueryTimeout.name(), ErrorCode::QueryTooLarge.name(), "result_too_large"];
        let is_costly = part("code").is_some_and(|code| costly.contains(&code));
        Self::Refused(if is_costly { Costly(text).into() } else { anyhow!(text) })
    }
}

/// Returns `true` when nobody answered, or when the network broke the connection. A part of an answer
/// is not silence, and a wrong certificate has no kind of this list.
pub fn is_silence(error: &anyhow::Error) -> bool {
    error.downcast_ref::<tokio::time::error::Elapsed>().is_some()
        || error.downcast_ref::<io::Error>().is_some_and(|error| {
            use io::ErrorKind as Kind;
            matches!(
                error.kind(),
                Kind::NotFound
                    | Kind::ConnectionRefused
                    | Kind::ConnectionReset
                    | Kind::ConnectionAborted
                    | Kind::HostUnreachable
                    | Kind::NetworkUnreachable
                    | Kind::NetworkDown
                    | Kind::TimedOut
                    | Kind::BrokenPipe
            )
        })
}

#[cfg(test)]
mod tests {
    use lobster_core::{Catalog, QueryResult, Stats};
    use lobster_plot::{Fields, Kind, Plot, Source};
    use serde_json::json;

    use super::super::drawn::check_all;
    use super::*;

    #[test]
    fn only_a_query_that_needed_too_much_is_costly() {
        let cases = [
            (422, "query_timeout", Cost::Large),
            (422, "query_too_large", Cost::Large),
            (422, "result_too_large", Cost::Large),
            (400, "invalid_query", Cost::Small),
            (401, "unauthorized", Cost::Small),
            (408, "canceled", Cost::Small),
            (429, "rate_limited", Cost::Small),
            (503, "busy", Cost::Small),
        ];
        for (status, code, cost) in cases {
            let body = json!({ "error": { "code": code, "message": "the reason" } }).to_string();
            let status = StatusCode::from_u16(status).expect("a status");
            let trouble = Trouble::of_answer(status, body.as_bytes());
            assert_eq!(trouble.cost(), cost, "{code}");
            assert_eq!(matches!(trouble, Trouble::Later(_)), [429, 503].contains(&status.as_u16()));
            if let Trouble::Refused(error) = trouble {
                assert!(error.to_string().ends_with(": the reason"), "{error}");
            }
        }
        let trouble = Trouble::of_answer(StatusCode::UNPROCESSABLE_ENTITY, b"no JSON");
        assert_eq!(trouble.cost(), Cost::Small);
    }

    #[test]
    fn too_many_records_and_too_many_rows_are_costly() {
        let records = check_all(true).expect_err("not all records are there");
        assert!(check_all(false).is_ok());

        let stats = Stats { truncated: true, ..Stats::default() };
        let answer = QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            stats,
            versions: None,
            source: None,
        };
        let plot = Plot::new(Source::Query("orders".to_owned()), Kind::Number);
        let catalog = Catalog::default();
        let fields = Fields::of_query(&catalog, Vec::new());
        let rows = lobster_plot::shape_of_large_groups(&plot, &fields, None, &answer);
        let rows = rows.expect_err("not all rows are there");
        for (error, start) in [(records, "there are more than"), (rows, "there are too many")] {
            let trouble = Trouble::of_input(error);
            assert_eq!(trouble.cost(), Cost::Large, "{start}");
            assert!(
                matches!(trouble, Trouble::Refused(error) if error.to_string().starts_with(start))
            );
        }
        assert_eq!(Trouble::of_input(InputError::new("no such field")).cost(), Cost::Small);
    }
}
