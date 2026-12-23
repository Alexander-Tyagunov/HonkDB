//! Work on another thread, so that a slow query does not stop the window.

use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui::Context;

/// A result that arrives later. Drop the task to ignore the result.
pub struct Task<T>(Receiver<T>);

impl<T: Send + 'static> Task<T> {
    /// Runs `work` and repaints the window when it is done.
    pub fn start(ctx: &Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            // The receiver is gone when nobody needs the result.
            let _ = sender.send(work());
            ctx.request_repaint();
        });
        Self(receiver)
    }
}

/// Takes the result out of `slot` when it is there.
pub fn finished<T>(slot: &mut Option<Task<T>>) -> Option<T> {
    let result = slot.as_ref()?.0.try_recv().ok()?;
    *slot = None;
    Some(result)
}
