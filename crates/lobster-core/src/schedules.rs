//! Scheduled actions: writes that a program makes at planned times.
//!
//! The file has the rule and the newest planned time that is done. Both change in the commit of the
//! run, so a program that stops at any moment runs an action not two times. After a long stop, a
//! missed action runs one time.

use std::fmt;
use std::time::Duration;

use lobster_store::Feature;
use serde::{Deserialize, Serialize};

use crate::catalog::validate_name;
use crate::database::{SCHEMA_TREE, Snapshot, damaged_schema};
use crate::error::InputError;
use crate::query::{Plan, count_patterns, plan};
use crate::triggers::MAX_RULE;
use crate::writer::Writer;
use crate::{Catalog, Error, Result, Timestamp};

/// The most scheduled actions of a database.
const MAX_SCHEDULES: usize = 100;
/// A run that starts later than this is a missed one.
const LATE: Duration = Duration::from_secs(10 * 60);
/// The most characters of an error in the file.
const MAX_ERROR: usize = 500;

/// Writes at planned times. Only a program that calls [`Writer::run_schedule`] runs them, such as
/// `lobster serve`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    /// The name in errors, in the history and in the log.
    pub name: String,
    /// When it runs and what it does, for example
    /// `every day at 09:00 do update invoices where due < today() set status = "late"`.
    pub rule: String,
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "schedule {}: {}", self.name, self.rule)
    }
}

/// A scheduled action with its last and its next run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleState {
    /// The action.
    pub schedule: Schedule,
    /// The planned time of the last run.
    pub last: Option<Timestamp>,
    /// Why the last run saved nothing.
    pub error: Option<String>,
    /// The planned time that must run now.
    pub due: Option<Timestamp>,
    /// The first planned time in the future.
    pub next: Option<Timestamp>,
}

/// What [`Writer::run_schedule`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleRun {
    /// The planned time, which is not the time of the run.
    pub planned: Timestamp,
    /// It was too late, and the rule has `skip missed`.
    pub is_skipped: bool,
    /// The writes of the action, without those of triggers.
    pub writes: u64,
}

/// What the file knows about the runs. Times are microseconds.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Done {
    /// The newest planned time that needs no run any more.
    until: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(crate) fn key(name: &str) -> String {
    format!("schedule/{name}")
}

fn read_done(bytes: Option<&[u8]>) -> Result<Done> {
    serde_json::from_slice(bytes.ok_or_else(damaged_schema)?).map_err(|_| damaged_schema())
}

impl Catalog {
    /// Checks the names, the times and the types in the scheduled actions.
    pub(crate) fn plans(&self) -> std::result::Result<Vec<Plan>, InputError> {
        let all = &self.schedules;
        if all.len() > MAX_SCHEDULES {
            let error = format!("a database can have at most {MAX_SCHEDULES} scheduled actions");
            return Err(InputError::new(error));
        }
        let mut plans = Vec::with_capacity(all.len());
        for (i, schedule) in all.iter().enumerate() {
            validate_name(&schedule.name)?;
            let wrong = |error| schedule.wrong(error);
            if all[..i].iter().any(|other| other.name == schedule.name) {
                return Err(wrong(InputError::new("another one has the same name")));
            }
            if schedule.rule.len() > MAX_RULE || schedule.rule.chars().any(char::is_control) {
                let hint = format!("use one line with at most {MAX_RULE} bytes");
                return Err(wrong(InputError::new("the text is wrong").hint(hint)));
            }
            let mut plan = plan(&schedule.rule).map_err(wrong)?;
            plan.check(self).map_err(wrong)?;
            plans.push(plan);
        }
        Ok(plans)
    }

    fn schedule(&self, name: &str) -> std::result::Result<(Schedule, Plan), InputError> {
        let place = self.schedules.iter().position(|schedule| schedule.name == name);
        let place = place.ok_or_else(|| {
            let known = self.schedules.iter().map(|schedule| schedule.name.as_str());
            InputError::unknown("scheduled action", name, known)
        })?;
        let schedule = self.schedules[place].clone();
        let mut plan = plan(&schedule.rule).map_err(|error| schedule.wrong(error))?;
        // This also finds the collections that the actions read.
        plan.check(self).map_err(|error| schedule.wrong(error))?;
        Ok((schedule, plan))
    }
}

impl Schedule {
    fn wrong(&self, error: InputError) -> InputError {
        error.in_rule(format!("the scheduled action '{}'", self.name))
    }
}

impl Snapshot {
    /// The scheduled actions with their last and next runs.
    pub fn schedules(&self, now: Timestamp) -> Result<Vec<ScheduleState>> {
        let catalog = self.catalog();
        if catalog.schedules.is_empty() {
            return Ok(Vec::new());
        }
        let schema = self.tree(SCHEMA_TREE)?;
        let states = catalog.schedules.iter().zip(catalog.plans()?).map(|(schedule, plan)| {
            let done = read_done(schema.get(key(&schedule.name).as_bytes())?.as_deref())?;
            let zone = plan.zone(catalog)?;
            Ok(ScheduleState {
                schedule: schedule.clone(),
                last: done.last.and_then(Timestamp::from_micros),
                error: done.error,
                due: plan.latest(now, zone).filter(|at| at.micros() > done.until),
                next: plan.next(now, zone),
            })
        });
        states.collect()
    }
}

impl Writer<'_> {
    /// Replaces all scheduled actions. The first run of a new or changed one is its next planned
    /// time.
    pub fn set_schedules(&mut self, schedules: Vec<Schedule>) -> Result<()> {
        let new = Catalog { schedules, ..self.catalog.clone() };
        new.check_patterns()?;
        self.in_time(|_| Ok(new.plans()?))?;
        if new.schedules == self.catalog.schedules {
            return Ok(());
        }
        if !new.schedules.is_empty() {
            // Older programs would not run them.
            self.txn.use_feature(Feature::Schedules)?;
        }
        let old = std::mem::replace(&mut self.catalog, new).schedules;
        for gone in old.iter().filter(|old| !self.catalog.schedules.contains(old)) {
            self.txn.delete(SCHEMA_TREE, key(&gone.name).as_bytes())?;
        }
        let now = Timestamp::now().micros();
        for schedule in self.catalog.schedules.clone() {
            if !old.contains(&schedule) {
                self.save_done(&schedule.name, &Done { until: now, last: None, error: None })?;
            }
        }
        self.change_schema();
        Ok(())
    }

    /// Runs a scheduled action when it is due at `now`. After an error, save nothing of this
    /// change and call [`Self::fail_schedule`].
    pub fn run_schedule(&mut self, name: &str, now: Timestamp) -> Result<Option<ScheduleRun>> {
        let (schedule, plan) = self.catalog.schedule(name)?;
        let done = self.done(name)?;
        let latest = plan.latest(now, plan.zone(&self.catalog)?);
        // Another program can have done it. A clock that goes back does not start a run again.
        let Some(planned) = latest.filter(|at| at.micros() > done.until) else { return Ok(None) };
        let late = now.micros() - planned.micros();
        let is_skipped = plan.skips_missed && i128::from(late) > LATE.as_micros() as i128;
        let until = planned.micros();
        let done = match is_skipped {
            true => Done { until, ..done },
            false => Done { until, last: Some(until), error: None },
        };
        self.save_done(name, &done)?;
        let writes = if is_skipped { 0 } else { self.run_plan(&schedule, &plan)? };
        Ok(Some(ScheduleRun { planned, is_skipped, writes }))
    }

    /// Runs a scheduled action now. Its planned times stay the same.
    pub fn try_schedule(&mut self, name: &str) -> Result<u64> {
        let (schedule, plan) = self.catalog.schedule(name)?;
        self.run_plan(&schedule, &plan)
    }

    /// Saves why a run failed. The action runs again at its next planned time, because the same
    /// data would give the same error now.
    pub fn fail_schedule(&mut self, name: &str, planned: Timestamp, error: &str) -> Result<()> {
        self.catalog.schedule(name)?;
        let until = planned.micros();
        if self.done(name)?.until >= until {
            return Ok(());
        }
        let error = error.chars().take(MAX_ERROR).collect();
        self.save_done(name, &Done { until, last: Some(until), error: Some(error) })
    }

    fn run_plan(&mut self, schedule: &Schedule, plan: &Plan) -> Result<u64> {
        self.refuse_role("run a scheduled action")?;
        let zone = plan.zone(&self.catalog)?;
        let _held = self.hold_patterns(count_patterns(&schedule.rule))?;
        self.run_planned(&schedule.name, &plan.actions, zone).map_err(|error| match error {
            Error::Input(error) => schedule.wrong(error).into(),
            other => other,
        })
    }

    fn done(&self, name: &str) -> Result<Done> {
        read_done(self.txn.tree(SCHEMA_TREE)?.get(key(name).as_bytes())?.as_deref())
    }

    fn save_done(&mut self, name: &str, done: &Done) -> Result<()> {
        let bytes = serde_json::to_vec(done).map_err(|_| damaged_schema())?;
        self.txn.put(SCHEMA_TREE, key(name).as_bytes(), &bytes)?;
        Ok(())
    }
}
