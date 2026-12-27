//! The commands with which the owner of a database reads and changes its history.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use lobster_core::{
    AFTER_PURGE, Access, Database, Error, History, Sight, StoreError, Zone, is_for_all,
};
use serde_json::{Value as Json, json};

use crate::changes::{Author, Changes};
use crate::history::{DEFAULT_LINES, Request, setting};
use crate::remote::address::is_remote;
use crate::remote::{self, RemoteArgs, Task};
use crate::target::{Named, Target};
use crate::values::Form;
use crate::{field, names, shell, term};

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
    /// Do not ask before --keep. It is for scripts
    #[arg(long, requires = "keep")]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl HistoryArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        if let Some(keep) = self.keep {
            let history = match keep.as_str() {
                "none" => None,
                "forever" => Some(History { days: None }),
                days => {
                    let days = days.parse().context("give a number of days, forever or none")?;
                    Some(History { days: Some(days) })
                }
            };
            let name = self.db.display();
            let text = match history {
                None => format!("This removes the whole history of {name} for ever."),
                Some(_) => format!("This can remove the older history of {name} for ever."),
            };
            if !is_sure(&self.db, &[text], self.yes)? {
                bail!("nothing was changed");
            }
            let change = match history {
                None => json!({ "op": "remove_history" }),
                Some(History { days }) => json!({ "op": "keep_history", "days": days }),
            };
            Target::open(&self.db, &self.remote, open)?.send(&change, false, Form::EXACT)?;
            term::line(format_args!("{}", setting(history)))?;
            if history.is_none() {
                term::line(format_args!("{AFTER_PURGE}"))?;
            }
            return Ok(());
        }
        if let Some(place) = self.remote.place(&self.db)? {
            return remote::run(place, Task::History(self.request())).map(drop);
        }
        term::line(format_args!("{}", self.request().answer(&open(&self.db)?.read()?)?))?;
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

/// Asks before a change that nobody can take back, when the database is on another computer. A command
/// for a file here names the file itself. Each text is a line, and a sign inside of one starts no new line.
fn is_sure(db: &Path, text: &[String], has_yes: bool) -> Result<bool> {
    let is_agreed = has_yes || !is_remote(db);
    Ok(is_agreed || field::agree_to_lines(text, false, "Continue?", "--yes")?)
}

/// The name of a person at the command line in the history.
pub const BY: &str = "command line";

/// The person at the command line, who can do everything.
pub fn author() -> Author {
    let (is_owner, can_set_rules) = (true, true);
    let (name, stops) = (BY.into(), Vec::new());
    Author { name, is_owner, can_set_rules, sight: Sight::ALL, stops, has_rights: None }
}

/// The commands of `lobster schema`.
#[derive(Subcommand)]
pub enum SchemaCommand {
    /// Make the changes of a JSON file, for example a new index of a very large collection
    ///
    /// The file has the same form as the body of `/v1/write`: `{"changes": [...]}`. All changes
    /// are saved, or none. They can take any time and change any number of records, and no server or
    /// app can use the database until they end. A new index needs about its size in memory. With
    /// <ssh://HOST>, the server makes them with its limits.
    Apply {
        db: PathBuf,
        /// The JSON file with the changes
        #[arg(long)]
        file: PathBuf,
        /// Do not ask before a change on another computer that removes data. It is for scripts
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

impl SchemaCommand {
    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        let Self::Apply { db, file, yes, remote } = self;
        let wrong = || format!("{} has no correct changes", file.display());
        let text = fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
        names::check(&text).with_context(wrong)?;
        let changes: Changes = serde_json::from_slice(&text).with_context(wrong)?;
        if let Some(place) = remote.place_to_sign(&db, changes.need_signature())? {
            let losses = changes.losses();
            let mut lines = vec![format!("In {}, this file", db.display())];
            lines.extend(losses);
            if lines.len() > 1 && !is_sure(&db, &lines, yes)? {
                bail!("nothing was changed");
            }
            return remote::run(place, Task::Write { body: &text }).map(drop);
        }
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
    /// Do not ask before a change on another computer. It is for scripts
    #[arg(long)]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl TriggerArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        let Self { db, collection, name, rule, remove, yes, remote } = self;
        let is_change = name.is_some();
        anyhow::ensure!(!is_change || remove || rule.is_some(), "give a rule, or --remove");
        check_all(&db, rule.as_deref(), yes)?;
        let mut target = Target::open_for_rules(&db, &remote, is_change, open)?;
        if is_change {
            let change = json!({
                "op": "set_trigger", "collection": collection, "name": name, "rule": rule,
            });
            target.send(&change, false, Form::EXACT)?;
        }
        for Named { collection, name, rule, .. } in after(is_change, target.triggers())? {
            let collection = collection.unwrap_or_default();
            term::line(format_args!("{collection} {name}: {rule}"))?;
        }
        Ok(())
    }
}

/// Asks before a rule that changes all records of a collection on another computer.
fn check_all(db: &Path, rule: Option<&str>, has_yes: bool) -> Result<()> {
    let Some(rule) = rule.filter(|rule| is_for_all(rule).unwrap_or(false)) else { return Ok(()) };
    let text = format!("This is for all records of a collection in {}:", db.display());
    let text = [text, format!("  {rule}")];
    anyhow::ensure!(is_sure(db, &text, has_yes)?, "nothing was changed");
    Ok(())
}

/// When the list does not come after a change, the person must know that the change is saved.
fn after<T>(is_change: bool, list: Result<T>) -> Result<T> {
    if is_change { list.context("the change is saved, but its list did not come") } else { list }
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
    /// Do not ask before a change on another computer. It is for scripts
    #[arg(long)]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl ScheduleArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        let Self { db, name, rule, remove, run, yes, remote } = self;
        let is_change = name.is_some();
        anyhow::ensure!(
            !is_change || run || remove || rule.is_some(),
            "give a rule, --run or --remove"
        );
        check_all(&db, rule.as_deref(), yes)?;
        let mut target = Target::open_for_rules(&db, &remote, is_change, open)?;
        if let Some(name) = name.as_ref().filter(|_| run) {
            let now = target.schedules()?.into_iter().find(|schedule| schedule.name == *name);
            check_all(&db, now.map(|schedule| schedule.rule).as_deref(), yes)?;
            let change = json!({ "op": "run_schedule", "name": name });
            let body = json!({ "changes": [change], "reason": format!("schedule {name}") });
            let answer = target.save(&body, Form::EXACT)?.map_err(|refusal| refusal.error)?;
            let answer: Json = serde_json::from_str(&answer)?;
            let runs = answer["triggers"].as_array().into_iter().flatten();
            let writes = runs.filter(|run| run["schedule"] == **name);
            let writes = writes.filter_map(|run| run["writes"].as_u64()).sum::<u64>();
            term::line(format_args!("{name}: {writes} writes"))?;
            return Ok(());
        }
        if is_change {
            let change = json!({ "op": "set_schedule", "name": name, "rule": rule });
            target.send(&change, false, Form::EXACT)?;
        }
        for Named { name, rule, next, error, .. } in after(is_change, target.schedules())? {
            term::line(format_args!("{name}: {rule}"))?;
            term::line(format_args!("  next run: {}", next.as_deref().unwrap_or("never")))?;
            if let Some(error) = error {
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
    /// Remove this role. No user can have it
    #[arg(long, requires = "name")]
    remove: bool,
    /// Do not ask before a change on another computer. It is for scripts
    #[arg(long)]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl RoleArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        let Self { db, name, rule, remove, yes, remote } = self;
        let is_change = name.is_some();
        anyhow::ensure!(!is_change || remove || rule.is_some(), "give a rule, or --remove");
        let mut target = Target::open_for_rules(&db, &remote, is_change, open)?;
        if let (Some(name), true, Target::File(_)) = (&name, remove, &target) {
            crate::users::check_unused(&db, name)?;
        }
        if let Some(name) = &name {
            let now = target.roles()?.into_iter().find(|role| role.name == *name);
            let now = now.map(|role| role.rule);
            let shown = |rule: &Option<String>| rule.clone().unwrap_or_else(|| "no role".into());
            let text = [
                format!("The role {name} in {}", db.display()),
                format!("  now: {}", shown(&now)),
                format!("  new: {}", shown(&rule)),
            ];
            if !is_sure(&db, &text, yes)? {
                bail!("nothing was changed");
            }
            let change = json!({ "op": "set_role", "name": name, "rule": rule, "expected": now });
            target.send(&change, false, Form::EXACT)?;
        }
        for Named { name, rule, .. } in after(is_change, target.roles())? {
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

    /// Without a role, everything.
    pub fn sight(self) -> Sight {
        let user = self.user;
        let access = self.role.map(|role| Access { role, user });
        Sight { access, ..Sight::ALL }
    }
}

/// Shows the time zone, or sets a new one.
pub fn zone(target: &mut Target, name: Option<&str>) -> Result<()> {
    if let Some(name) = name {
        Zone::find(name)?;
        target.send(&json!({ "op": "set_time_zone", "zone": name }), false, Form::EXACT)?;
    }
    term::line(format_args!("{}", target.zone()?.name()))?;
    Ok(())
}

/// The arguments of `lobster write`.
#[derive(Args)]
pub struct WriteArgs {
    /// The file, or the address of a server, <ssh://HOST> or <http://127.0.0.1:7600>
    pub db: PathBuf,
    /// For example: update orders where id = 7 set status = "paid"
    action: String,
    /// Show the records before and after the change, but save nothing
    #[arg(long)]
    dry_run: bool,
    /// Why, for the history
    #[arg(long)]
    reason: Option<String>,
    /// Do not ask before a change of all records. It is for scripts
    #[arg(long)]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl WriteArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<ExitCode> {
        let Self { db, action, dry_run, reason, yes, remote } = self;
        if !shell::agrees(&action, &db.display().to_string(), yes || dry_run)? {
            bail!("nothing was changed");
        }
        let change = json!({ "op": "run", "action": action });
        let body = json!({ "changes": [change], "dry_run": dry_run, "reason": reason });
        let (text, code) = match Target::open(&db, &remote, open)?.save(&body, Form::EXACT)? {
            Ok(answer) => (answer, ExitCode::SUCCESS),
            Err(refusal) => (refusal.json, ExitCode::FAILURE),
        };
        term::line(format_args!("{}", text.trim_end()))?;
        Ok(code)
    }
}

/// After an undo of a change of the schema.
pub const SCHEMA_STAYS: &str = "what it changed in the schema stays, for example a new field";

pub fn undo(target: &mut Target, change: u64) -> Result<()> {
    let keeps_schema = match target {
        Target::File(db) => {
            let undone = db.change_alone(|writer| {
                writer.sign(BY, None);
                writer.undo(change)
            })?;
            let count = undone.records.len();
            term::line(format_args!("took back change {change}: {count} records"))?;
            undone.keeps_schema
        }
        #[cfg(unix)]
        Target::Remote(_) => {
            let undo = json!({ "op": "undo", "change": change });
            let answer = target.send(&undo, false, Form::EXACT)?;
            // An older server does not say how many records it changed.
            match answer["undone_records"].as_u64() {
                Some(count) => {
                    term::line(format_args!("took back change {change}: {count} records"))?;
                }
                None => term::line(format_args!("took back change {change}"))?,
            }
            answer["schema_kept"] == true
        }
    };
    if keeps_schema {
        term::line(format_args!("{SCHEMA_STAYS}"))?;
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

/// The arguments of `lobster purge`.
#[derive(Args)]
pub struct PurgeArgs {
    /// The file, or the address of a server, <ssh://HOST> or <http://127.0.0.1:7600>
    pub db: PathBuf,
    collection: String,
    id: u64,
    /// Do not ask before a change on another computer. It is for scripts
    #[arg(long)]
    yes: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl PurgeArgs {
    pub fn run(self, open: impl FnOnce(&Path) -> Result<Database>) -> Result<()> {
        let Self { db, collection, id, yes, remote } = self;
        let text = format!("This removes {collection} {id} from {} for ever.", db.display());
        if !is_sure(&db, &[text], yes)? {
            bail!("nothing was changed");
        }
        purge(&mut Target::open(&db, &remote, open)?, &collection, id)
    }
}

fn purge(target: &mut Target, name: &str, id: u64) -> Result<()> {
    match target {
        Target::File(db) => db
            .change_alone(|writer| {
                writer.sign(BY, None);
                writer.purge(name, id)
            })
            .map_err(|error| match damaged(&error) {
                Some(text) => anyhow!("{text}. {DAMAGE_HELP}"),
                None => error.into(),
            })?,
        #[cfg(unix)]
        Target::Remote(_) => {
            let change = json!({ "op": "purge", "collection": name, "id": id.to_string() });
            target.send(&change, false, Form::EXACT)?;
        }
    }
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
