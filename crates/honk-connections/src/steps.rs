//! The parts of a connection on its way, so that a person sees what happens now and what took the time.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::place::{Place, Proxy};

/// One part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Google accepts the key of this computer.
    Key,
    /// The way to the computer of the server.
    Server,
    /// The server adds a user. This runs at the same time as [`Step::Server`].
    User,
    /// The first answers of the database.
    Database,
}

impl Step {
    /// The words for the person.
    pub fn text(self, place: &Place) -> &'static str {
        match (self, place.proxy(), place.way().0) {
            (Self::Key, ..) => "Google accepts the key of this computer",
            (Self::Server, Some(Proxy::Google(_)), _) => "Sign in to the server through Google",
            (Self::Server, Some(Proxy::Command(_)), _) => {
                "Sign in to the server through your tunnel"
            }
            (Self::Server, None, Some(_)) => "Sign in to the server with SSH",
            (Self::Server, None, None) => "Reach the server",
            (Self::User, ..) => "Make your access to the database",
            (Self::Database, ..) => "Open the database",
        }
    }
}

/// One part with its time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Which one it is.
    pub step: Step,
    begun: Option<Instant>,
    seconds: Option<f32>,
}

impl Part {
    /// The time that it took. `None` before its end.
    pub fn seconds(&self) -> Option<f32> {
        self.seconds
    }

    /// Whether it began and did not end yet.
    pub fn is_running(&self) -> bool {
        self.begun.is_some() && self.seconds.is_none()
    }
}

/// The parts of one connection. Each clone is the same connection.
#[derive(Clone, Debug, Default)]
pub struct Steps(Arc<Mutex<Vec<Part>>>);

impl Steps {
    fn lock(&self) -> MutexGuard<'_, Vec<Part>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins again, with these parts in their order.
    pub fn plan(&self, has_key: bool, has_user: bool) {
        let all = [
            (Step::Key, has_key),
            (Step::User, has_user),
            (Step::Server, true),
            (Step::Database, true),
        ];
        let all = all.into_iter().filter(|(_, is_there)| *is_there);
        *self.lock() = all.map(|(step, _)| Part { step, begun: None, seconds: None }).collect();
    }

    /// The part begins now.
    pub fn begin(&self, step: Step) {
        for part in self.lock().iter_mut().filter(|part| part.step == step) {
            part.begun.get_or_insert_with(Instant::now);
        }
    }

    /// The part is done.
    pub fn end(&self, step: Step) {
        for part in self.lock().iter_mut().filter(|part| part.is_running() && part.step == step) {
            part.seconds = part.begun.map(|begun| begun.elapsed().as_secs_f32());
        }
    }

    /// This part is not necessary any more.
    pub fn skip(&self, step: Step) {
        self.lock().retain(|part| part.step != step);
    }

    /// The program that connects started. It does all parts before the database at the same time.
    pub fn go(&self) {
        self.begin(Step::Server);
        self.begin(Step::User);
    }

    /// The program says that a part is done. The database comes after all others.
    pub fn done(&self, step: Step) {
        self.end(step);
        if !self.all().iter().any(Part::is_running) {
            self.begin(Step::Database);
        }
    }

    /// All parts, as they are now.
    pub fn all(&self) -> Vec<Part> {
        self.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_has_a_time_only_after_its_end() {
        let steps = Steps::default();
        steps.plan(false, true);
        let names = |steps: &Steps| steps.all().iter().map(|part| part.step).collect::<Vec<_>>();
        assert_eq!(names(&steps), [Step::User, Step::Server, Step::Database]);
        // One that did not begin cannot end, and one that is not in the plan is no part.
        steps.end(Step::Server);
        steps.begin(Step::Key);
        assert!(steps.all().iter().all(|part| !part.is_running() && part.seconds().is_none()));
        steps.begin(Step::Server);
        assert!(steps.all()[1].is_running());
        steps.end(Step::Server);
        let part = steps.all()[1];
        assert!(!part.is_running() && part.seconds().is_some());
        // The database waits for both parts before it.
        steps.plan(true, true);
        steps.begin(Step::Key);
        steps.end(Step::Key);
        steps.go();
        steps.done(Step::Server);
        assert!(!steps.all()[3].is_running());
        steps.done(Step::User);
        assert!(steps.all()[3].is_running());
    }
}
