//! `lobster user`: the commands for the owner of the database file.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use lobster_core::Date;

use super::look::look_for;
use super::{APP_DAYS, Grant, Knowledge, New, Rights, Role, User, change, load, path, today};
use crate::term;

#[derive(Subcommand)]
pub enum Command {
    /// Add an app, and print its token one time
    Add {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// Who or what uses it, for example "website". It is the result of `me()` in a role
        name: String,
        /// read, write, admin or backup for the complete database, or a role from `lobster role`
        #[arg(long, default_value = "read")]
        role: String,
        /// Can it use the notes of agents? For a role from `lobster role`, its rule decides
        #[arg(long, value_enum, default_value_t)]
        knowledge: Knowledge,
        #[command(flatten)]
        end: End,
        /// Use the name of a removed user again. A role can give the new user the records of the
        /// earlier one
        #[arg(long)]
        again: bool,
    },
    /// Show the names, the rights, the last days and the last use
    List {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
    /// Change the rights or the last day of a user. A server uses them from the next request
    Change {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
        /// read, write, admin or backup for the complete database, or a role from `lobster role`
        #[arg(long)]
        role: Option<String>,
        /// Can it use the notes of agents?
        #[arg(long, value_enum)]
        knowledge: Option<Knowledge>,
        #[command(flatten)]
        end: End,
    },
    /// Print a new token for an app. The old one stops
    Token {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
    },
    /// Let a user publish live views, or take this right away with --off. An admin always has it
    ///
    /// Everybody whom the network lets reach the port of live views can read them, without an account.
    #[cfg(unix)]
    Publish {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
        /// Take the right away. The live views of this user stop
        #[arg(long)]
        off: bool,
    },
    /// Remove a user. A server that runs refuses it from the next request
    Remove {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
    },
}

/// When a user stops.
#[derive(Args)]
pub struct End {
    /// It stops after this number of days. A new app has 90
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    days: Option<u16>,
    /// It never stops. An app with the role admin always needs an end
    #[arg(long, conflicts_with = "days")]
    no_end: bool,
}

pub fn run(command: Command) -> Result<()> {
    let mut out = term::out();
    match command {
        Command::Add { db, name, role, knowledge, end, again } => {
            let rights = Rights { grant: Grant::parse(&role), knowledge };
            let note = note(&db, &rights.grant)?;
            let days = (!end.no_end).then_some(end.days.unwrap_or(APP_DAYS));
            let token = super::add(&db, New { name: &name, rights, days, again })?;
            if let Some(note) = note {
                eprintln!("{note}");
            }
            eprintln!("This is the only time that you see this token:");
            writeln!(out, "{token}")?;
        }
        Command::List { db } => {
            for user in load(&path(&db))?.users {
                writeln!(out, "{}", line(&user))?;
            }
        }
        Command::Change { db, name, role, knowledge, end } => {
            if role.is_none() && knowledge.is_none() && end.days.is_none() && !end.no_end {
                bail!("say what to change: --role, --knowledge, --days or --no-end");
            }
            let note = role.as_ref().map(|role| note(&db, &Grant::parse(role))).transpose()?;
            let user = change_user(&db, &name, role.as_deref(), knowledge, &end)?;
            if let Some(note) = note.flatten() {
                eprintln!("{note}");
            }
            writeln!(out, "{}", line(&user))?;
            #[cfg(unix)]
            if user.access.is_none() {
                say_stop(&db, &user.name)?;
            }
        }
        Command::Token { db, name } => {
            let token = super::renew(&db, &name)?;
            eprintln!("The old token stopped. This is the only time that you see the new one:");
            writeln!(out, "{token}")?;
        }
        #[cfg(unix)]
        Command::Publish { db, name, off } => {
            permit_publish(&db, &name, !off)?;
            let can = if off { "cannot" } else { "can" };
            writeln!(out, "{name} {can} publish live views now")?;
            if off {
                say_stop(&db, &name)?;
            }
        }
        Command::Remove { db, name } => {
            super::remove(&db, &name)?;
            writeln!(out, "removed {name}")?;
            #[cfg(unix)]
            say_stop(&db, &name)?;
        }
    }
    Ok(())
}

/// Gives a user the rights that somebody named, and keeps the others.
fn change_user(
    db: &Path,
    name: &str,
    role: Option<&str>,
    knowledge: Option<Knowledge>,
    end: &End,
) -> Result<User> {
    let mut changed = None;
    change(db, |file| {
        let user = file.user(name)?;
        let mut rights = user.rights();
        if let Some(role) = role {
            rights.grant = Grant::parse(role);
            // The rule of a role decides, and a smaller role cannot keep a larger right.
            if Rights::check(&rights).is_err() {
                rights.knowledge = Knowledge::None;
            }
        }
        rights.knowledge = knowledge.unwrap_or(rights.knowledge);
        rights.check()?;
        if end.no_end {
            user.last_day = None;
        } else if let Some(days) = end.days {
            user.last_day = Some(today() + i32::from(days));
        }
        if user.last_day.is_none() && rights.grant == Grant::All(Role::Admin) {
            bail!("the token of an admin needs an end. Use --days");
        }
        user.set(rights);
        changed = Some(user.clone());
        Ok(())
    })?;
    changed.ok_or_else(|| anyhow::anyhow!("there is no user '{name}'"))
}

/// One line of the list.
fn line(user: &User) -> String {
    let day = |day: i32| {
        Date::from_days(day.into()).map_or_else(|| "not valid".into(), |day| day.to_string())
    };
    let end = user.last_day.map_or_else(|| "no end".into(), |last| format!("until {}", day(last)));
    let access = user.access.map(Role::name).or_else(|| user.role.clone()).unwrap_or_default();
    let knowledge = match user.knowledge {
        Knowledge::None => "",
        Knowledge::Use => "  can use notes",
        Knowledge::Add => "  can use and add notes",
    };
    let publish = if user.publish { "  can publish live views" } else { "" };
    let used = user.keys.iter().map(|key| key.used).max();
    let used = used.map(|used| format!("  used {}", day(used))).unwrap_or_default();
    format!("{}  {access}  {end}{used}{knowledge}{publish}", user.name)
}

#[cfg(unix)]
fn permit_publish(db: &Path, name: &str, can: bool) -> Result<()> {
    change(db, |file| {
        let user = file.user(name)?;
        if can && user.role.is_some() {
            bail!("a user with a role of the database sees only some records. It cannot publish");
        }
        user.publish = can;
        Ok(())
    })
}

/// Tells how many live views end with the right of a user.
#[cfg(unix)]
fn say_stop(db: &Path, name: &str) -> Result<()> {
    let views = lobster_views::Views::of(db).all()?;
    let is_own =
        |view: &&lobster_views::View| view.by.as_deref() == Some(name) && view.stopped.is_none();
    let count = views.iter().filter(is_own).count();
    if count > 0 {
        eprintln!("The server stops its live views within some seconds: {count}");
    }
    Ok(())
}

fn note(db: &Path, grant: &Grant) -> Result<Option<String>> {
    let Grant::Some(role) = grant else { return Ok(None) };
    Ok(Some(look_for(db, role)?.note(role)))
}
