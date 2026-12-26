//! The log of the frames: what the commands of the owner changed, and how many passes went out. It
//! never has a pass, a key or a value.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::json;

use super::clock::Moment;
use super::definition::{Definition, Folder, Id};
use crate::log;

/// The time between two lines about passes, and between two about the same problem.
const PAUSE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Seen {
    /// The version and the hash of the key of each frame.
    frames: HashMap<Id, (u64, String)>,
    passes: BTreeMap<String, u64>,
    counted: Option<Moment>,
    problem: Option<Moment>,
}

#[derive(Default)]
pub struct Watch(Mutex<Seen>);

fn is_time(last: &mut Option<Moment>) -> bool {
    let now = Moment::now();
    if last.is_some_and(|last| now.since(last) < PAUSE) {
        return false;
    }
    *last = Some(now);
    true
}

fn event(name: &str, id: &Id) {
    log::line(&json!({ "event": name, "frame": id.to_string() }));
}

impl Watch {
    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn count_pass(&self, id: &Id) {
        *self.lock().passes.entry(id.to_string()).or_default() += 1;
    }

    /// The line has only the name of the file. The other causes can have a part of its content.
    pub fn cannot_read(&self, error: &anyhow::Error) {
        if is_time(&mut self.lock().problem) {
            log::error(&format!("cannot read a frame, so it shows nothing: {error}"));
        }
    }

    /// Compares the folder with the last look.
    pub fn look(&self, folder: &Folder) {
        let found = folder.all().and_then(|ids| {
            let mut frames = HashMap::new();
            for id in ids {
                if let Some(Definition { version, key_sha256, .. }) = folder.find(&id)? {
                    frames.insert(id, (version, key_sha256));
                }
            }
            Ok(frames)
        });
        let frames = match found {
            Ok(frames) => frames,
            Err(error) => return self.cannot_read(&error),
        };
        let mut seen = self.lock();
        for (id, (version, key)) in &frames {
            match seen.frames.get(id) {
                None => event("published", id),
                Some((old, _)) if old != version => event("changed", id),
                Some(_) => {}
            }
            if seen.frames.get(id).is_some_and(|(_, old)| old != key) {
                event("key_replaced", id);
            }
        }
        for id in seen.frames.keys().filter(|id| !frames.contains_key(*id)) {
            event("stopped", id);
        }
        seen.frames = frames;
        if !seen.passes.is_empty() && is_time(&mut seen.counted) {
            let passes = std::mem::take(&mut seen.passes);
            log::line(&json!({ "event": "passes", "frames": passes }));
        }
    }
}
