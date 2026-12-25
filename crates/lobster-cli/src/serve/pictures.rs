//! The memory for a picture that an agent reads with `read_file`.

use std::sync::{Arc, Mutex, PoisonError};

use super::api::App;
use super::limits::{Picture, Place, User};

/// It goes with one request to the tool, which knows the size of the file. The memory comes back with
/// the answer, because the client must have all of it before another request can use the memory.
#[derive(Clone)]
pub struct Room {
    app: Arc<App>,
    user: Arc<User>,
    used: Arc<Mutex<Option<Picture>>>,
}

impl Room {
    pub(super) fn new(app: Arc<App>, user: Arc<User>) -> Self {
        Self { app, user, used: Arc::default() }
    }

    /// Waits for the memory, but not for long.
    pub async fn take(&self, bytes: usize) -> Option<Picture> {
        self.app.limits.picture(&self.user, bytes).await
    }

    /// Keeps the memory for the answer, which has the picture.
    pub fn keep(&self, picture: Picture) {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
    }

    /// The memory of the answer, if it has a picture. The token can then read the next one.
    pub(super) fn memory(&self) -> Option<Place> {
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner).take();
        used.map(|picture| picture.memory)
    }
}
