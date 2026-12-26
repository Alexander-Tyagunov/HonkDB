//! The commands with which the owner of a database reads and changes its history.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use lobster_core::{
    AFTER_PURGE, Access, Database, Error, History, InputError, Role, Schedule, StoreError,
    Timestamp, Trigger, Zone,
};

use crate::changes::{Author, Changes};
use crate::history::{DEFAULT_LINES, Request, setting};
use crate::remote::{self, RemoteArgs, Task};
use crate::values::Form;
use crate::{names, term};

/// The arguments of `lobster history`.
#[derive(Args)]
pub struct HistoryArgs {
    pub db: PathBuf,
    /// Show the changes of one record of this collection
    #[arg(requires = "id")]
    collection: Option<String>,
    id: Option<u64>,
    /// Show the records of this change
    #[arg(long, conflicts_with = "collection")]
    change: Option<u64>,
    /// Show at most this many changes or records
    #[arg(long, default_value_t = DEFAULT_LINES)]
    limit: usize,
    /// Keep the history for this many days, or `forever`, or `none` to stop it and remove all of it
    #[arg(long, value_name = "DAYS", conflicts_with_all = ["collection", "change"])]
    keep: Option<String>,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl HistoryArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        if let Some(place) = self.remote.place(&self.db)? {
            if self.keep.is_some() {
                bail!("--keep needs the file of the database. Run it on the computer that has it");
            }
            return remote::run(place, Task::History(self.request())).map(drop);
        }
        let db = open(&self.db)?;
        if let Some(keep) = self.keep {
            let history = match keep.as_str() {
                "none" => None,
                "forever" => Some(History { days: None }),
                days => {
                    let days = days.parse().context("give a number of days, forever or none")?;
                    Some(History { days: Some(days) })
                }
            };
            db.change_alone(|writer| {
                writer.sign(BY, None);
                writer.set_history(history)
            })?;
            term::line(format_args!("{}", setting(history)))?;
            if history.is_none() {
                term::line(format_args!("{AFTER_PURGE}"))?;
            }
            return Ok(());
        }
        term::line(format_args!("{}", self.request().answer(&db.read()?)?))?;
        Ok(())
    }

    fn request(&self) -> Request {
        Request {
            collection: self.collection.clone(),
            id: self.id,
            change: self.change,
            before: None,
            limit: Some(self.limit),
        }
    }
}

/// The name of a person at the command line in the history.
pub const BY: &str = "command line";

/// The person at the command line, who can do everything.
pub fn author() -> Author {
    Author { name: BY.into(), is_owner: true, access: None, stops: Vec::new() }
}

/// The commands of `lobster schema`.
#[derive(Subcommand)]
pub enum SchemaCommand {
    /// Make the changes of a JSON file, for example a new index of a very large collection
    ///
    /// The file has the same form as the body of `/v1/write`: `{"changes": [...]}`. All changes
    /// are saved, or none. They can take any time and change any number of records, and no server or
    /// app can use the database until they end. A new index needs about its size in memory.
    Apply {
        db: PathBuf,
        /// The JSON file with the changes
        #[arg(long)]
        file: PathBuf,
    },
}

impl SchemaCommand {
    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        let Self::Apply { db, file } = self;
        let wrong = || format!("{} has no correct changes", file.display());
        let text = fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
        names::check(&text).with_context(wrong)?;
        let changes: Changes = serde_json::from_slice(&text).with_context(wrong)?;
        let changes = changes.with_text(text).without_limits();
        let db = open(&db).map_err(|error| match error.downcast_ref() {
            Some(Error::Store(StoreError::Locked)) => {
                error.context("a server or an app has this database open: stop it, and try again")
            }
            _ => error,
        })?;
        eprintln!(
            "This has no limits. A new index needs about its size in memory until it is saved, and \
             no server or app can open the database until the end."
        );
        let answer = changes.save_as(&db, author(), Form::EXACT)?;
        term::line(format_args!("{answer}"))?;
        Ok(())
    }
}

/// The arguments of `lobster trigger`.
#[derive(Args)]
pub struct TriggerArgs {
    pub db: PathBuf,
    #[arg(requires = "name")]
    collection: Option<String>,
    name: Option<String>,
    /// For example: on update when status = "paid" do insert payments { order: id, amount: total }
    #[arg(conflicts_with = "remove")]
    rule: Option<String>,
    /// Remove this trigger
    #[arg(long, requires = "name")]
    remove: bool,
}

impl TriggerArgs {
    pub fn run(self, db: &Database) -> Result<()> {
        if let (Some(collection), Some(name)) = (self.collection, self.name) {
            anyhow::ensure!(self.remove || self.rule.is_some(), "give a rule, or --remove");
            let rule = self.rule;
            db.change(move |writer| {
                writer.sign(BY, None);
                let mut all = writer.catalog().collection(&collection)?.triggers.clone();
                let place = all.iter().position(|trigger| trigger.name == name);
                match (&rule, place) {
                    (Some(rule), Some(i)) => all[i].rule.clone_from(rule),
                    (Some(rule), None) => {
                        all.push(Trigger { name: name.clone(), rule: rule.clone() });
                    }
                    (None, Some(i)) => drop(all.remove(i)),
                    (None, None) => {
                        let error = format!("{collection} has no trigger '{name}'");
                        return Err(InputError::new(error).into());
                    }
                }
                writer.set_triggers(&collection, all)
            })?;
        }
        for collection in &db.read()?.catalog().collections {
            for Trigger { name, rule } in &collection.triggers {
                term::line(format_args!("{} {name}: {rule}", collection.name))?;
            }
        }
        Ok(())
    }
}

/// The arguments of `lobster schedule`.
#[derive(Args)]
pub struct ScheduleArgs {
    pub db: PathBuf,
    name: Option<String>,
    /// For example: every day at 09:00 do delete drafts where done
    #[arg(conflicts_with_all = ["remove", "run"])]
    rule: Option<String>,
    /// Remove this action
    #[arg(long, requires = "name", conflicts_with = "run")]
    remove: bool,
    /// Run this action now. Its planned times stay the same
    #[arg(long, requires = "name")]
    run: bool,
}

impl ScheduleArgs {
    pub fn run(self, db: &Database) -> Result<()> {
        if let Some(name) = self.name {
            if self.run {
                let action = name.clone();
                let writes = db.change(move |writer| {
                    writer.sign(BY, Some(&format!("schedule {action}")));
                    writer.try_schedule(&action)
                })?;
                term::line(format_args!("{name}: {writes} writes"))?;
                return Ok(());
            }
            anyhow::ensure!(self.remove || self.rule.is_some(), "give a rule, --run or --remove");
            let rule = self.rule;
            db.change(move |writer| {
                writer.sign(BY, None);
                let mut all = writer.catalog().schedules.clone();
                let place = all.iter().position(|schedule| schedule.name == name);
                match (&rule, place) {
                    (Some(rule), Some(i)) => all[i].rule.clone_from(rule),
                    (Some(rule), None) => {
                        all.push(Schedule { name: name.clone(), rule: rule.clone() });
                    }
                    (None, Some(i)) => drop(all.remove(i)),
                    (None, None) => {
                        let error = format!("there is no scheduled action '{name}'");
                        return Err(InputError::new(error).into());
                    }
                }
                writer.set_schedules(all)
            })?;
        }
        for state in db.read()?.schedules(Timestamp::now())? {
            let next = state.next.map_or("never".into(), |next| next.to_string());
            let Schedule { name, rule } = state.schedule;
            term::line(format_args!("{name}: {rule}"))?;
            term::line(format_args!("  next run: {next}"))?;
            if let Some(error) = state.error {
                term::line(format_args!("  the last run failed: {error}"))?;
            }
        }
        Ok(())
    }
}

/// The arguments of `lobster role`.
#[derive(Args)]
pub struct RoleArgs {
    pub db: PathBuf,
    name: Option<String>,
    /// For example: read customers, products; write orders where total < 100
    #[arg(conflicts_with = "remove")]
    rule: Option<String>,
    /// Remove this role. Its tokens can then do nothing
    #[arg(long, requires = "name")]
    remove: bool,
}

impl RoleArgs {
    pub fn run(self, db: &Database) -> Result<()> {
        if let Some(name) = self.name {
            anyhow::ensure!(self.remove || self.rule.is_some(), "give a rule, or --remove");
            let rule = self.rule;
            db.change(move |writer| {
                writer.sign(BY, None);
                let mut all = writer.catalog().roles.clone();
                let place = all.iter().position(|role| role.name == name);
                match (&rule, place) {
                    (Some(rule), Some(i)) => all[i].rule.clone_from(rule),
                    (Some(rule), None) => all.push(Role { name: name.clone(), rule: rule.clone() }),
                    (None, Some(i)) => drop(all.remove(i)),
                    (None, None) => {
                        let error = format!("there is no role '{name}'");
                        return Err(InputError::new(error).into());
                    }
                }
                writer.set_roles(all)
            })?;
        }
        for Role { name, rule } in &db.read()?.catalog().roles {
            term::line(format_args!("{name}: {rule}"))?;
        }
        Ok(())
    }
}

/// Reads as a client with a role does.
#[derive(Args)]
pub struct AccessArgs {
    /// Permit only what this role permits, see `lobster role`
    #[arg(long)]
    role: Option<String>,
    /// The name of the client, which is the result of `me()` in the role
    #[arg(long, requires = "role", default_value = "agent")]
    user: String,
}

impl AccessArgs {
    pub fn is_given(&self) -> bool {
        self.role.is_some()
    }

    pub fn access(self) -> Option<Access> {
        Some(Access { role: self.role?, user: self.user })
    }
}

/// Shows the time zone, or sets a new one.
pub fn zone(db: &Database, name: Option<&str>) -> Result<()> {
    if let Some(name) = name {
        let zone = Zone::find(name)?;
        db.change_alone(|writer| {
            writer.sign(BY, None);
            writer.set_zone(zone)
        })?;
    }
    term::line(format_args!("{}", db.read()?.catalog().zone()?.name()))?;
    Ok(())
}

pub fn undo(db: &Database, change: u64) -> Result<()> {
    let undone = db.change_alone(|writer| {
        writer.sign(BY, None);
        writer.undo(change)
    })?;
    term::line(format_args!("took back change {change}: {} records", undone.records.len()))?;
    if undone.keeps_schema {
        term::line(format_args!("what it changed in the schema stays, for example a new field"))?;
    }
    Ok(())
}

pub const DAMAGE_HELP: &str =
    "Run `lobster check`, and read \"When a file is damaged\" in docs/backup.md";

/// Says that a change in a damaged file did nothing. LobsterDB finds the damage before it writes the
/// change to the file. The text can name pages and collections, so it is only for the owner.
pub fn damaged(error: &Error) -> Option<String> {
    let is_damage = matches!(error, Error::Store(StoreError::Corrupt(_)));
    is_damage.then(|| format!("nothing was changed or purged: {error}"))
}

pub fn purge(db: &Database, name: &str, id: u64) -> Result<()> {
    db.change_alone(|writer| {
        writer.sign(BY, None);
        writer.purge(name, id)
    })
    .map_err(|error| match damaged(&error) {
        Some(text) => anyhow!("{text}. {DAMAGE_HELP}"),
        None => error.into(),
    })?;
    writeln!(
        term::out(),
        "removed {name} {id} and its history. {AFTER_PURGE} See docs/after-purge.md"
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nobody may think that the data is gone, and a client may not think so after another error.
    #[test]
    fn only_damage_says_that_nothing_was_purged() {
        let text = damaged(&StoreError::Corrupt("a saved answer is not valid".into()).into());
        let text = text.unwrap_or_default();
        assert!(text.starts_with("nothing was changed or purged: "), "{text}");
        assert!(text.ends_with("a saved answer is not valid"), "{text}");
        assert_eq!(damaged(&StoreError::CommitUnknown.into()), None);
    }
}
