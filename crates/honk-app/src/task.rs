//! Work on another thread, so that a slow query does not stop the window.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use eframe::egui::Context;

/// Work that saves nothing.
const FAULT: &str =
    "An internal fault stopped this work. Try again, or close the app and open it again.";
/// Work that changes the database. The fault can come after the commit.
pub const CHANGE_FAULT: &str = "An internal fault stopped this change, so it is not known if it was saved. Close the \
     app, open it again, and look at your data before you try again.";
/// Work that writes a file.
pub const FILE_FAULT: &str = "An internal fault stopped this work, so the file can be missing or not complete. Do not use \
     it, and write it again.";

/// A result that arrives later. Drop the task to ignore the result.
pub struct Task<T> {
    result: Receiver<T>,
    fault: &'static str,
}

/// What arrives when the work ends with a panic and has no result.
pub trait Answer {
    /// `text` says what happened.
    fn fault(text: &'static str) -> Self;
}

impl<T, E: From<&'static str>> Answer for Result<T, E> {
    fn fault(text: &'static str) -> Self {
        Err(E::from(text))
    }
}

impl<T> Answer for Option<T> {
    fn fault(_: &'static str) -> Self {
        None
    }
}

impl<T> Answer for Vec<T> {
    fn fault(_: &'static str) -> Self {
        Self::new()
    }
}

impl Answer for () {
    fn fault(_: &'static str) -> Self {}
}

/// Repaints the window at the end of the work, also after a panic.
struct Repaint(Context);

impl Drop for Repaint {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

impl<T: Send + 'static> Task<T> {
    /// Runs `work` and repaints the window when it is done.
    pub fn start(ctx: &Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (sender, result) = mpsc::channel();
        let repaint = Repaint(ctx.clone());
        thread::spawn(move || {
            // The values drop in reverse order, so the window sees the end of the sender.
            let repaint = repaint;
            let sender = sender;
            let result = work();
            #[cfg(test)]
            tests::fail(&repaint.0);
            // The receiver is gone when nobody needs the result.
            let _ = sender.send(result);
            drop(sender);
            drop(repaint);
        });
        Self { result, fault: FAULT }
    }

    /// Says something else when the work ends with a panic.
    pub fn on_fault(self, fault: &'static str) -> Self {
        Self { fault, ..self }
    }
}

/// Takes the result out of `slot` when it is there. Work that ended with a panic gives an error.
pub fn finished<T: Answer>(slot: &mut Option<Task<T>>) -> Option<T> {
    let task = slot.as_ref()?;
    let result = match task.result.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => T::fault(task.fault),
    };
    *slot = None;
    Some(result)
}

#[cfg(test)]
pub mod tests {
    use eframe::egui::{Context, Id};

    fn id() -> Id {
        Id::unique("work ends with a panic")
    }

    /// Makes all work of this window end with a panic after its last step, or stops that.
    pub fn set_fault(ctx: &Context, is_on: bool) {
        ctx.data_mut(|data| data.insert_temp(id(), is_on));
    }

    pub fn fail(ctx: &Context) {
        let is_on = ctx.data(|data| data.get_temp::<bool>(id())).unwrap_or_default();
        assert!(!is_on, "a fault for a test");
    }
}
