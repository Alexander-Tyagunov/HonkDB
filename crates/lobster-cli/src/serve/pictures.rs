//! The memory for a picture that an agent reads with `read_file`.

use std::sync::{Arc, Mutex, PoisonError};

use super::api::App;
use super::limits::{Kind, Picture, Place, User};

/// It goes with one request to the tool, which knows the size of the file. The memory comes back with
/// the answer, because the client must have all of it before another request can use the memory.
#[derive(Clone)]
pub struct Room {
    app: Arc<App>,
    user: Arc<User>,
    /// The memory for an answer that is no picture.
    small: Arc<Mutex<Option<Place>>>,
    used: Arc<Mutex<Option<Picture>>>,
}

impl Room {
    pub(super) fn new(app: Arc<App>, user: Arc<User>, small: Option<Place>) -> Self {
        Self { app, user, small: Arc::new(Mutex::new(small)), used: Arc::default() }
    }

    /// Waits for the memory, but not for long. The call must give back its place for queries before: a
    /// call that waits must hold nothing that another one needs to finish. So this gives back the small
    /// memory too.
    pub async fn take(&self, bytes: usize) -> Option<Picture> {
        drop(self.small());
        self.app.limits.picture(&self.user, bytes).await
    }

    /// Waits for a place for queries again, now with the memory, as each query does.
    pub async fn place(&self) -> Option<Place> {
        self.app.limits.take(&self.user, Kind::Queries, 1).await
    }

    /// Keeps the memory for the answer, which has the picture.
    pub fn keep(&self, picture: Picture) {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
    }

    pub(super) fn small(&self) -> Option<Place> {
        self.small.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// The memory of the answer, if it has a picture. The token can then read the next one.
    pub(super) fn memory(&self) -> Option<Place> {
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner).take();
        used.map(|picture| picture.memory)
    }
}
