//! The errors of the database server, in the form that a browser gets.
//!
//! The browser gets only the parts that explain an error in the request of the person. All that says
//! something about the server goes to the log.

use hyper::StatusCode;
use serde::{Deserialize, Serialize};

use super::api::broken;
use super::route::Reply;
use super::upstream::Answer;
use crate::log;

#[derive(Deserialize, Serialize)]
struct Whole {
    error: Parts,
}

/// The parts of the contract in `docs/api`. Others do not go to the browser.
#[derive(Deserialize, Serialize)]
struct Parts {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<u32>,
}

pub fn of_server(answer: &Answer) -> Reply {
    let status = answer.status;
    match status {
        StatusCode::BAD_REQUEST
        | StatusCode::FORBIDDEN
        | StatusCode::NOT_FOUND
        | StatusCode::CONFLICT
        | StatusCode::PAYLOAD_TOO_LARGE
        | StatusCode::UNPROCESSABLE_ENTITY
        | StatusCode::INSUFFICIENT_STORAGE => {
            let text = serde_json::from_slice::<Whole>(&answer.body);
            match text.and_then(|whole| serde_json::to_string(&whole)) {
                Ok(text) => Reply::new(status, "application/json", text),
                Err(_) => {
                    broken(&format!("the database server answered {status} without a reason"))
                }
            }
        }
        StatusCode::UNAUTHORIZED => Reply::signed_out(),
        StatusCode::TOO_MANY_REQUESTS => {
            let seconds = answer.wait.unwrap_or(1).clamp(1, 60);
            Reply::wait(seconds, "The database server gets too many requests.")
        }
        StatusCode::REQUEST_TIMEOUT | StatusCode::SERVICE_UNAVAILABLE => Reply::busy(),
        StatusCode::MISDIRECTED_REQUEST => {
            // With this status, the page would think that its own address is old.
            log::error("the database server does not accept the address that lobster web uses");
            let message = "The web server cannot use the database server. Its log has the reason.";
            Reply::error(StatusCode::BAD_GATEWAY, message)
        }
        status => broken(&format!("the database server answered {status}")),
    }
}
