//! Runs the scheduled actions of the database.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lobster_core::{Error, Result, Timestamp};
use serde_json::json;

use super::api::App;
use crate::log;

/// The time between two looks at the clock.
const TICK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });
/// After a problem with the disk, wait before the next try.
const PAUSE: Duration = Duration::from_secs(60);
/// The time for the checks and the computed fields of all records that a run changes. The other
/// writers wait for a run, and a slow pattern can need a second for one long text.
const RULE_TIME: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });

/// Runs until the task stops. A run that is on its way then is saved completely or not at all.
pub async fn run_all(app: Arc<App>) {
    loop {
        let look = Arc::clone(&app);
        // A panic in one run must not end the others.
        let result = tokio::task::spawn_blocking(move || look.run_due()).await;
        let is_well = matches!(result, Ok(true));
        tokio::time::sleep(if is_well { TICK } else { PAUSE }).await;
    }
}

/// The tests are one hour ahead, so an action is due at once.
fn now() -> Timestamp {
    let ahead = if cfg!(test) { 3_600_000_000 } else { 0 };
    let now = Timestamp::now();
    Timestamp::from_micros(now.micros() + ahead).unwrap_or(now)
}

impl App {
    /// Runs all actions whose time is there. Returns `false` when the disk has a problem.
    fn run_due(&self) -> bool {
        let states = match self.db.read().and_then(|snapshot| snapshot.schedules(now())) {
            Ok(states) => states,
            Err(error) => return self.disk_failed(&error),
        };
        for state in states {
            let Some(planned) = state.due else { continue };
            // The actions wait in the file until there is room.
            if let Some(reason) = self.disk.refusal(&self.db, 0) {
                log::error(reason);
                return false;
            }
            let name = state.schedule.name;
            let start = Instant::now();
            let (status, writes) = match self.run_one(&name) {
                Ok(None) => continue,
                Ok(Some(run)) if run.is_skipped => ("skipped", 0),
                Ok(Some(run)) => ("done", run.writes),
                Err(Error::Input(error)) => {
                    let (name, message) = (name.clone(), error.to_string());
                    let saved = self.db.change(move |writer| {
                        sign(writer, &name);
                        writer.fail_schedule(&name, planned, &message)
                    });
                    if let Err(error) = saved {
                        return self.disk_failed(&error);
                    }
                    ("failed", 0)
                }
                Err(error) => return self.disk_failed(&error),
            };
            self.metrics.add_run(status);
            // The error can have data, so it is in the database and not in the log.
            log::line(&json!({
                "event": "schedule", "name": name, "planned": planned.to_string(),
                "status": status, "writes": writes,
                "ms": (start.elapsed().as_secs_f64() * 100_000.0).round() / 100.0,
            }));
        }
        true
    }

    fn run_one(&self, name: &str) -> Result<Option<lobster_core::ScheduleRun>> {
        let name = name.to_owned();
        self.db.change(move |writer| {
            // The owner can remove it at this moment.
            if !writer.catalog().schedules.iter().any(|schedule| schedule.name == name) {
                return Ok(None);
            }
            sign(writer, &name);
            writer.limit_rules(RULE_TIME);
            writer.run_schedule(&name, now())
        })
    }

    fn disk_failed(&self, error: &Error) -> bool {
        log::error(&error.to_string());
        self.stop_after_failed_sync();
        false
    }
}

fn sign(writer: &mut lobster_core::Writer<'_>, name: &str) {
    writer.sign(&format!("schedule {name}"), None);
}
