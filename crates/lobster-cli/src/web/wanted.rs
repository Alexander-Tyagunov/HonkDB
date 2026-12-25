//! The work on a file runs only while somebody waits for its result.
//!
//! It stops when the browser closes the connection, as it does after a cancel, and when the session
//! ends. A stop drops the work, and with it the file process and the place of the person.

use std::time::Duration;

use hyper::StatusCode;
use tokio::sync::oneshot;

use super::api::App;
use super::route::{Reply, Step};
use super::sessions::Signed;

/// The time between two looks at the clock, the account and the token. A sign-out needs no look.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1000 });

/// The request has this value. The server drops a request when its connection ends.
pub struct Waiting(#[allow(dead_code, reason = "only its end matters")] oneshot::Sender<()>);

/// Sees the end of [`Waiting`], also from another task.
pub struct Gone(oneshot::Receiver<()>);

pub fn wait() -> (Waiting, Gone) {
    let (waiting, gone) = oneshot::channel();
    (Waiting(waiting), Gone(gone))
}

impl App {
    /// Does the work of a request, and drops it when nobody wants its result any more. Never use this for
    /// a write that is on its way to the database server.
    pub async fn while_wanted<T>(
        &self,
        signed: &Signed,
        gone: Gone,
        work: impl Future<Output = Step<T>>,
    ) -> Step<T> {
        tokio::select! {
            done = work => done,
            // Nobody reads this answer.
            _ = gone.0 => Err(Reply::error(StatusCode::REQUEST_TIMEOUT, "The browser went away.")),
            () = self.over(signed) => Err(Reply::signed_out()),
        }
    }

    /// Waits for the end of a session.
    async fn over(&self, signed: &Signed) {
        let look = async {
            loop {
                tokio::time::sleep(LOOK_AGAIN).await;
                // The time can be over before anything removes the session.
                let Some(now) = self.sessions.peek_at(&signed.id) else { return };
                // This ends the session of a changed account. An error of the database server does not.
                let _ = self.keep(&now).await;
            }
        };
        tokio::select! {
            () = signed.end.clone().wait() => {}
            () = look => {}
        }
    }
}
