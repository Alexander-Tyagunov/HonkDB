//! Triggers: writes that the database does itself after a write of a record.
//!
//! A trigger is one line of LobsterQuery in the schema. It runs in the same transaction, so its
//! error stops the complete change. It cannot use files, the network or a loop, and it has limits.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lobster_store::{Feature, Tree};
use serde::{Deserialize, Serialize};

use crate::catalog::validate_name;
use crate::database::View;
use crate::error::InputError;
use crate::query::{Action, Deadline, On, Rule, Write, actions, count_patterns, rule};
use crate::writer::Writer;
use crate::{Catalog, Collection, Error, QueryOptions, Result, Value, Zone};

/// The most triggers of a collection.
const MAX_TRIGGERS: usize = 100;
/// The most bytes of a rule.
pub(crate) const MAX_RULE: usize = 4000;
/// A trigger can start another one. A chain has at most this many of them.
const MAX_STEPS: usize = 8;
/// The most records that a chain can change.
const MAX_CHANGED: usize = 10_000;
/// The longest time of a chain.
const MAX_TIME: Duration = Duration::from_secs(1);
/// A scheduled action has no client that waits, but other writers wait for it.
const MAX_PLANNED_CHANGED: usize = 100_000;
const MAX_PLANNED_TIME: Duration = Duration::from_secs(5);
/// Stands for the scheduled action in [`Triggers::running`].
const PLANNED: (usize, usize) = (usize::MAX, 0);
/// The most memory of a search in a chain.
const MAX_MEMORY: usize = 64 << 20;
/// [`TriggerRun::changed`] has at most this many ids.
const MAX_IDS: usize = 100;

/// A rule that writes after each write to a collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    /// The name in errors and in results.
    pub name: String,
    /// When it runs and what it does, for example
    /// `on update when status = "paid" do insert payments { order: id, amount: total }`.
    pub rule: String,
}

impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "trigger {}: {}", self.name, self.rule)
    }
}

/// What a trigger or a scheduled action did in one change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerRun {
    /// The collection of the trigger, or `None` for a scheduled action.
    pub collection: Option<String>,
    /// The name of the trigger or of the action.
    pub trigger: String,
    /// How many times it ran.
    pub times: u64,
    /// How many writes it made.
    pub writes: u64,
    /// The first records that it wrote: ids by collection.
    pub changed: BTreeMap<String, Vec<u64>>,
}

/// The id of a record, and its values before and after the write.
type Written<'r> = (u64, Option<&'r [Value<'static>]>, Option<&'r [Value<'static>]>);

/// The triggers of the change that is open now.
#[derive(Debug, Default)]
pub(crate) struct Triggers {
    /// An undo and a purge write exact states, so no trigger runs.
    pub(crate) are_off: bool,
    /// The change has only a part of its writes, so nobody can save it.
    pub(crate) has_failed: bool,
    /// The collection and the position of each trigger that runs now.
    running: Vec<(usize, usize)>,
    /// The start of the chain, and the records that it changed.
    started: Option<Instant>,
    changed: usize,
    /// The time of all chains, and its limit.
    used: Duration,
    limit: Option<Duration>,
    runs: Vec<TriggerRun>,
}

/// A trigger with a parsed rule.
pub(crate) struct Ready {
    name: String,
    rule: Rule,
}

impl Ready {
    /// Returns `true` when an action adds a record to the collection and gives no value to the field.
    pub(crate) fn inserts_without(&self, collection: &str, field: &str) -> bool {
        self.rule.actions.iter().any(|action| action.inserts_without(collection, field))
    }
}

impl Triggers {
    pub(crate) fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// Gives a collection its new name in the runs until now.
    pub(crate) fn rename(&mut self, collection: &str, to: &str) {
        for run in &mut self.runs {
            if run.collection.as_deref() == Some(collection) {
                run.collection = Some(to.to_owned());
            }
            if let Some(ids) = run.changed.remove(collection) {
                run.changed.insert(to.to_owned(), ids);
            }
        }
    }
}

impl Catalog {
    /// Checks the names and the types in the triggers of a collection.
    pub(crate) fn triggers(
        &self,
        collection: &Collection,
    ) -> std::result::Result<Vec<Ready>, InputError> {
        let all = &collection.triggers;
        if all.len() > MAX_TRIGGERS {
            let error = format!("{} can have at most {MAX_TRIGGERS} triggers", collection.name);
            return Err(InputError::new(error));
        }
        let mut ready = Vec::with_capacity(all.len());
        for (i, trigger) in all.iter().enumerate() {
            validate_name(&trigger.name)?;
            let wrong = |error: InputError| {
                error.in_rule(format!("the trigger '{}' of {}", trigger.name, collection.name))
            };
            if all[..i].iter().any(|other| other.name == trigger.name) {
                return Err(wrong(InputError::new("another trigger has the same name")));
            }
            // An agent reads one line for each trigger.
            if trigger.rule.len() > MAX_RULE || trigger.rule.chars().any(char::is_control) {
                let hint = format!("use one line with at most {MAX_RULE} bytes");
                return Err(wrong(InputError::new("the text is wrong").hint(hint)));
            }
            let mut rule = rule(&trigger.rule).map_err(wrong)?;
            rule.check(self, collection).map_err(wrong)?;
            ready.push(Ready { name: trigger.name.clone(), rule });
        }
        Ok(ready)
    }
}

impl View for Writer<'_> {
    fn tree(&self, name: &str) -> Result<Tree<'_>> {
        Ok(self.txn.tree(name)?)
    }
}

impl Writer<'_> {
    /// Replaces the triggers of a collection. They run from the next write on, in this order.
    pub fn set_triggers(&mut self, collection: &str, triggers: Vec<Trigger>) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let new = Collection { triggers, ..self.catalog.collections[c].clone() };
        new.check_patterns()?;
        self.in_time(|_| Ok(self.catalog.triggers(&new)?))?;
        if new == self.catalog.collections[c] {
            return Ok(());
        }
        if !new.triggers.is_empty() {
            // Older programs would not run them.
            self.txn.use_feature(Feature::Triggers)?;
        }
        self.catalog.collections[c] = new;
        self.change_schema();
        Ok(())
    }

    /// Lets all triggers of this change together use at most this time. Without it, only each chain
    /// has a limit, so a long import can finish.
    pub fn limit_triggers(&mut self, time: Duration) {
        self.change.triggers.limit = Some(time);
    }

    /// What the triggers did in this change, in the order of their first run.
    pub fn trigger_runs(&self) -> &[TriggerRun] {
        &self.change.triggers.runs
    }

    pub(crate) fn has_triggers(&self, c: usize) -> bool {
        !self.change.triggers.are_off && !self.catalog.collections[c].triggers.is_empty()
    }

    /// Runs the triggers of a record after its write.
    pub(crate) fn fire(
        &mut self,
        c: usize,
        on: On,
        id: u64,
        old: Option<&[Value<'static>]>,
        new: Option<&[Value<'static>]>,
    ) -> Result<()> {
        if !self.has_triggers(c) {
            return Ok(());
        }
        self.load_formulas(c)?;
        let all = Arc::clone(&self.formulas[&c].triggers);
        for (i, Ready { name, rule }) in all.all.iter().enumerate() {
            // A trigger does not start itself, also not over another one.
            if !rule.is_on(on) || self.change.triggers.running.contains(&(c, i)) {
                continue;
            }
            let state = &mut self.change.triggers;
            let is_first = state.running.is_empty();
            if is_first {
                (state.started, state.changed) = (Some(Instant::now()), 0);
            }
            let result = self.run_trigger((c, i), name, rule, (id, old, new));
            let state = &mut self.change.triggers;
            if is_first && let Some(started) = state.started.take() {
                state.used += started.elapsed();
            }
            state.has_failed |= result.is_err();
            result.map_err(|error| match error {
                Error::Input(error) => {
                    let of = &self.catalog.collections[c].name;
                    if self.change.limits.is_some() {
                        // The error can have data that the client cannot see.
                        let error = format!("the trigger '{name}' of {of} stopped this change");
                        return InputError::new(error).into();
                    }
                    error.in_rule(format!("the trigger '{name}' of {of}")).into()
                }
                other => other,
            })?;
        }
        Ok(())
    }

    fn run_trigger(
        &mut self,
        (c, i): (usize, usize),
        name: &str,
        rule: &Rule,
        written: Written<'_>,
    ) -> Result<()> {
        let (id, old, new) = written;
        let event = rule.event(&self.catalog.collections[c], id, old, new);
        let end = self.deadline()?;
        if !rule.applies(&self.catalog, event, end)? {
            return Ok(());
        }
        let state = &mut self.change.triggers;
        if state.running.len() >= MAX_STEPS {
            let error = format!("a chain can have at most {MAX_STEPS} triggers");
            return Err(InputError::new(error).into());
        }
        state.running.push((c, i));
        let of = self.catalog.collections[c].name.clone();
        let place = self.note_run(Some(of), name);
        self.run_actions(&rule.actions, place, self.catalog.zone()?, Some((c, rule, written)))?;
        self.change.triggers.running.pop();
        Ok(())
    }

    /// Runs an action that a person wrote, such as `delete drafts where day < today() - 30`. A `;` is
    /// between two of them. It has the limits of a scheduled action. The result has the first records
    /// that it wrote, and [`Writer::trigger_runs`] does not have it.
    pub fn run_action(&mut self, text: &str) -> Result<TriggerRun> {
        // Its condition could tell something about a hidden record.
        self.refuse_role("run an action")?;
        if text.len() > MAX_RULE {
            let error = InputError::new("the action is too long");
            return Err(error.hint(format!("use at most {MAX_RULE} bytes")).into());
        }
        let mut all = actions(text)?;
        let zone = self.catalog.zone()?;
        all.iter_mut().try_for_each(|action| action.check(&self.catalog, zone, None))?;
        let _held = self.hold_patterns(count_patterns(text))?;
        // No trigger and no scheduled action can have this name.
        self.run_planned("", &all, zone)?;
        let runs = &mut self.change.triggers.runs;
        let place = runs.iter().position(|run| run.collection.is_none() && run.trigger.is_empty());
        let place = place.ok_or_else(|| InputError::new("the action did not run"))?;
        Ok(runs.remove(place))
    }

    /// Runs the actions of a scheduled action, and returns the number of their writes.
    pub(crate) fn run_planned(
        &mut self,
        name: &str,
        actions: &[Action],
        zone: Zone,
    ) -> Result<u64> {
        let state = &mut self.change.triggers;
        state.running.push(PLANNED);
        (state.started, state.changed) = (Some(Instant::now()), 0);
        let place = self.note_run(None, name);
        let result = self.run_actions(actions, place, zone, None);
        let state = &mut self.change.triggers;
        state.running.pop();
        if let Some(started) = state.started.take() {
            state.used += started.elapsed();
        }
        state.has_failed |= result.is_err();
        result?;
        Ok(state.runs[place].writes)
    }

    /// Counts a run, and returns its place in the list.
    fn note_run(&mut self, collection: Option<String>, name: &str) -> usize {
        let state = &mut self.change.triggers;
        let same = |run: &TriggerRun| run.trigger == name && run.collection == collection;
        let place = state.runs.iter().position(same).unwrap_or_else(|| {
            state.runs.push(TriggerRun {
                collection,
                trigger: name.to_owned(),
                times: 0,
                writes: 0,
                changed: BTreeMap::new(),
            });
            state.runs.len() - 1
        });
        state.runs[place].times += 1;
        place
    }

    fn run_actions(
        &mut self,
        actions: &[Action],
        place: usize,
        zone: Zone,
        start: Option<(usize, &Rule, Written<'_>)>,
    ) -> Result<()> {
        for action in actions {
            for read in &action.reads {
                // The changes of an index wait in memory, and the search must see them.
                self.write_indexes(*read)?;
            }
            let (started, limit) = self.time()?;
            let options = QueryOptions {
                timeout: Some(limit),
                started: Some(started),
                max_memory: MAX_MEMORY,
                ..QueryOptions::default()
            };
            let event = start.map(|(c, rule, (id, old, new))| {
                rule.event(&self.catalog.collections[c], id, old, new)
            });
            let left = self.limits().0 - self.change.triggers.changed;
            let writes = action.writes(self, &self.catalog, zone, event, left, &options)?;
            self.write_all(writes, place)?;
        }
        Ok(())
    }

    fn write_all(&mut self, writes: Write, place: usize) -> Result<()> {
        match writes {
            Write::Insert(name, given) => {
                self.count_write()?;
                let zone = self.catalog.zone()?;
                let target = self.catalog.collection(&name)?.clone();
                let mut values = target.defaults(zone)?;
                let mut is_given = vec![false; values.len()];
                for (f, value) in given {
                    values[f] = value;
                    is_given[f] = true;
                }
                self.calculate_defaults(&name, &mut values, |f| is_given[f])?;
                let id = self.insert(&name, None, &values)?;
                self.note_write(place, &name, id);
            }
            Write::Update(name, ids, set) => {
                let c = self.catalog.position(&name)?;
                for id in ids {
                    // A trigger of an earlier record can delete this one.
                    if !self.exists(c, id)? {
                        continue;
                    }
                    self.count_write()?;
                    let record = self.load(c, id)?;
                    let end = self.deadline()?;
                    let fields = &self.catalog.collections[c].fields;
                    let new = set.of(id, &record, fields, end)?;
                    self.update(&name, id, &new)?;
                    self.note_write(place, &name, id);
                }
            }
            Write::Delete(name, ids) => {
                let c = self.catalog.position(&name)?;
                for id in ids {
                    if !self.exists(c, id)? {
                        continue;
                    }
                    self.count_write()?;
                    self.delete(&name, id)?;
                    self.note_write(place, &name, id);
                }
            }
        }
        Ok(())
    }

    /// Counts one write of a trigger before it happens.
    fn count_write(&mut self) -> Result<()> {
        self.time()?;
        let most = self.limits().0;
        let state = &mut self.change.triggers;
        state.changed += 1;
        if state.changed > most {
            let error = format!("one run can change at most {most} records with triggers");
            return Err(InputError::new(error).into());
        }
        Ok(())
    }

    fn note_write(&mut self, place: usize, collection: &str, id: u64) {
        let run = &mut self.change.triggers.runs[place];
        run.writes += 1;
        if run.changed.values().map(Vec::len).sum::<usize>() < MAX_IDS {
            let ids = run.changed.entry(collection.to_owned()).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }

    /// The most records and the longest time of the chain that runs now.
    fn limits(&self) -> (usize, Duration) {
        match self.change.triggers.running.first() {
            Some(first) if *first == PLANNED => (MAX_PLANNED_CHANGED, MAX_PLANNED_TIME),
            _ => (MAX_CHANGED, MAX_TIME),
        }
    }

    fn deadline(&self) -> Result<Deadline> {
        let (started, limit) = self.time()?;
        Ok(Deadline::since(started, Some(limit)))
    }

    /// A start and a limit that end with the time of the triggers. An error names this limit and not
    /// the time that was left.
    fn time(&self) -> Result<(Instant, Duration)> {
        let state = &self.change.triggers;
        let elapsed = state.started.map_or(Duration::ZERO, |started| started.elapsed());
        let one = (self.limits().1, elapsed);
        let all = state.limit.map_or(one, |limit| (limit, state.used + elapsed));
        let left = |(limit, used): (Duration, Duration)| limit.saturating_sub(used);
        let (limit, used) = if left(all) < left(one) { all } else { one };
        if used >= limit {
            return Err(InputError::new("the triggers and actions need too much time")
                .hint("add an index for their conditions, or send fewer changes at once")
                .into());
        }
        let now = Instant::now();
        Ok(now.checked_sub(used).map_or((now, limit - used), |start| (start, limit)))
    }
}
