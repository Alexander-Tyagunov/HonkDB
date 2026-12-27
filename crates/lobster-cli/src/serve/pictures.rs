//! The memory for a picture that an agent reads with `read_file`.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::watch;

use super::api::App;
use super::limits::{Kind, Picture, Place, User};
use crate::log;
use crate::users::Signed;

/// It goes with one request to the tool, which knows the size of the file. The memory comes back with
/// the answer, because the client must have all of it before another request can use the memory.
#[derive(Clone)]
pub struct Room {
    app: Arc<App>,
    user: Arc<User>,
    token: Arc<Signed>,
    gone: Gone,
    /// The memory for an answer that is no picture.
    small: Arc<Mutex<Option<Place>>>,
    used: Arc<Mutex<Option<Picture>>>,
}

/// Its sender goes away together with the client. Nobody sends a value.
pub(super) type Gone = watch::Receiver<()>;

impl Room {
    pub(super) fn new(
        app: Arc<App>,
        user: Arc<User>,
        token: Arc<Signed>,
        gone: Gone,
        small: Option<Place>,
    ) -> Self {
        let small = Arc::new(Mutex::new(small));
        Self { app, user, token, gone, small, used: Arc::default() }
    }

    /// Waits for the memory, and then for a place for queries, as each query does. The call must give back
    /// its first place before: a call that waits must hold nothing that another one needs to finish. So
    /// this gives back the small memory too.
    pub async fn enter(&self, bytes: usize) -> Option<(Picture, Place)> {
        drop(self.small());
        let wait = async {
            let memory = self.app.limits.picture(&self.user, bytes).await?;
            Some((memory, self.app.limits.take(&self.user, Kind::Queries, 1).await?))
        };
        // The library runs the call as a task of its own, which goes on when the client is gone. It would
        // keep its place in each queue, and the next call of the same token would wait behind it.
        let mut gone = self.gone.clone();
        tokio::select! {
            biased;
            _ = gone.changed() => None,
            found = wait => found,
        }
    }

    /// Says if the token of the request is still valid. The owner can remove it while the call waits.
    pub fn has_token(&self) -> bool {
        self.app.users.has(&self.token).unwrap_or_else(|error| {
            log::error(&format!("{error:#}"));
            false
        })
    }

    /// Keeps the memory for the answer, which has the picture.
    pub fn keep(&self, picture: Picture) {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
    }

    pub(super) fn small(&self) -> Option<Place> {
        self.small.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// The memory of the answer, if it has a picture. The token can then prepare the next one.
    pub(super) fn memory(&self) -> Option<Place> {
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner).take();
        used.map(|picture| picture.memory)
    }
}
