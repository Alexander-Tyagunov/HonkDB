//! One question to the program of a cloud, which can wait for the person in the browser.

use eframe::egui::Ui;

use crate::connections::google::{self, Signing};
use crate::task::{Task, finished};

/// A question to the cloud, and its last answer.
pub struct Search<T> {
    task: Option<Task<Result<T, String>>>,
    pub found: Option<T>,
    pub error: Option<String>,
    pub signing: Signing,
}

impl<T> Default for Search<T> {
    fn default() -> Self {
        Self { task: None, found: None, error: None, signing: Signing::default() }
    }
}

impl<T> Drop for Search<T> {
    /// The program of the cloud would wait for the page in the browser for ever.
    fn drop(&mut self) {
        self.signing.stop();
    }
}

impl<T: Send + 'static> Search<T> {
    pub fn start(
        ui: &Ui,
        work: impl FnOnce(&Signing) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let signing = Signing::default();
        let own = signing.clone();
        let task = Some(Task::start(ui.ctx(), move || work(&own)));
        Self { task, found: None, error: None, signing }
    }

    /// Whether the answer came in this frame.
    pub fn end(&mut self) -> bool {
        match finished(&mut self.task) {
            Some(Ok(found)) => self.found = Some(found),
            Some(Err(error)) => self.error = Some(google::plain(error)),
            None => return false,
        }
        true
    }

    pub fn is_running(&self) -> bool {
        self.task.is_some()
    }

    pub fn is_new(&self) -> bool {
        self.task.is_none() && self.found.is_none() && self.error.is_none()
    }
}
