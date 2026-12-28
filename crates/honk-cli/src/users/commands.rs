//! `honk user`: the commands that manage the people and the apps of a server.

use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use anyhow::Context;
use anyhow::Result;
use clap::{Args, Subcommand};
#[cfg(unix)]
use serde::Deserialize;

use super::look::look_for;
use super::orders::{Done, Order, Shown, list};
use super::{APP_DAYS, Knowledge, people};
use crate::remote::RemoteArgs;
#[cfg(unix)]
use crate::remote::client::{Access, Client, Refused};
use crate::term;
#[cfg(unix)]
use crate::web::upstream::Call;

#[derive(Subcommand)]
pub enum Command {
    /// Make the first admin, and print a one-time password for this person
    ///
    /// The person joins with it from their own computer, and can select another name there. When the
    /// first admin has no computer yet, the command prints a new one-time password.
    Setup {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// The name until the person selects one
        #[arg(long, default_value = people::FIRST)]
        name: String,
    },
    /// Add an app and print its token, or add a person and print a one-time password
    Add {
        #[command(flatten)]
        at: At,
        /// Who or what uses it, for example "website". It is the result of `me()` in a role
        name: String,
        /// It is a person, who joins from each computer with a one-time password
        #[arg(long)]
        person: bool,
        /// read, write, admin or backup for the complete database, or a role from `honk role`
        #[arg(long, default_value = "read")]
        role: String,
        /// Can it use the notes of agents? For a role from `honk role`, its rule decides, and an admin
        /// always can
        #[arg(long, value_enum, default_value_t)]
        knowledge: Knowledge,
        #[command(flatten)]
        end: End,
        /// Use the name of a removed user again. A role can give the new user the records of the
        /// earlier one
        #[arg(long)]
        again: bool,
    },
    /// Show the names, the rights, the last days, the computers and the last use
    List {
        #[command(flatten)]
        at: At,
    },
    /// Change the rights or the last day of a user. A server uses them from the next request
    Change {
        #[command(flatten)]
        at: At,
        name: String,
        /// read, write, admin or backup for the complete database, or a role from `honk role`
        #[arg(long)]
        role: Option<String>,
        /// Can it use the notes of agents? An admin always can
        #[arg(long, value_enum)]
        knowledge: Option<Knowledge>,
        #[command(flatten)]
        end: End,
    },
    /// Print a new token for an app. The old one stops
    Token {
        #[command(flatten)]
        at: At,
        name: String,
    },
    /// Print a one-time password for another computer of a person
    Invite {
        #[command(flatten)]
        at: At,
        name: String,
        /// Stop all computers that the person has now, for example after a loss
        #[arg(long)]
        end_others: bool,
    },
    /// Remove a computer of a person. A server that runs refuses it from the next request
    Forget {
        #[command(flatten)]
        at: At,
        name: String,
        /// The name of the computer in `honk user list`
        computer: String,
    },
    /// Let a user publish live views, or take this right away with --off. An admin always has it
    ///
    /// Everybody whom the network lets reach the port of live views can read them, without an account.
    #[cfg(unix)]
    Publish {
        #[command(flatten)]
        at: At,
        name: String,
        /// Take the right away. The live views of this user stop
        #[arg(long)]
        off: bool,
    },
    /// Remove a user. A server that runs refuses it from the next request
    Remove {
        #[command(flatten)]
        at: At,
        name: String,
    },
}

/// The database whose users the command shows or changes.
#[derive(Args)]
pub struct At {
    /// The file, or <ssh://HOST> for a server on another computer
    db: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
}

#[cfg(test)]
impl At {
    pub fn file(db: PathBuf) -> Self {
        Self { db, remote: RemoteArgs::default() }
    }
}

/// When a user stops.
#[derive(Args)]
pub struct End {
    /// It stops after this number of days. A new app has 90, and a new person has no end
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    days: Option<u16>,
    /// It never stops. An app with the role admin always needs an end
    #[arg(long, conflicts_with = "days")]
    no_end: bool,
}

/// The users of a file here, or of a server on another computer.
enum Place {
    File(PathBuf),
    #[cfg(unix)]
    Remote(Box<Client>),
}

impl Place {
    fn open(at: At, is_change: bool) -> Result<Self> {
        match at.remote.place_to_sign(&at.db, is_change)? {
            #[cfg(unix)]
            Some(place) => Ok(Self::Remote(Box::new(Client::new(Access::open(place)?)?))),
            #[cfg(not(unix))]
            Some(_) => anyhow::bail!("ssh:// works only on macOS and Linux"),
            None => Ok(Self::File(at.db)),
        }
    }

    fn list(&mut self) -> Result<Vec<Shown>> {
        match self {
            Self::File(db) => list(db),
            #[cfg(unix)]
            Self::Remote(client) => {
                #[derive(Deserialize)]
                struct Users {
                    users: Vec<Shown>,
                }
                let users: Users = serde_json::from_str(&client.get(Call::Users, b"")?)
                    .context("the database server did not list the users")?;
                Ok(users.users)
            }
        }
    }

    fn run(&mut self, order: &Order) -> Result<Done> {
        match self {
            Self::File(db) => {
                if let Some(role) = order.database_role() {
                    eprintln!("{}", look_for(db, &role)?.note(&role));
                }
                order.run(db)
            }
            #[cfg(unix)]
            Self::Remote(client) => {
                let answered = client.sign(Call::ChangeUsers, &serde_json::to_vec(order)?)?;
                serde_json::from_str(&answered.map_err(Refused::into_error)?)
                    .context("the change is saved, but the server gave a wrong answer")
            }
        }
    }
}

impl Command {
    /// The file or the address of the database.
    pub fn db(&self) -> &Path {
        match self {
            Self::Setup { db, .. } => db,
            Self::Add { at, .. }
            | Self::List { at }
            | Self::Change { at, .. }
            | Self::Token { at, .. }
            | Self::Invite { at, .. }
            | Self::Forget { at, .. }
            | Self::Remove { at, .. } => &at.db,
            #[cfg(unix)]
            Self::Publish { at, .. } => &at.db,
        }
    }
}

pub fn run(command: Command) -> Result<()> {
    let (at, order) = match command {
        Command::Setup { db, name } => {
            let (name, password) = people::setup(&db, &name)?;
            eprintln!(
                "The first admin is '{name}'. This is the only time that you see this one-time \
                 password. It works one time in the next 24 hours:"
            );
            writeln!(term::out(), "{password}")?;
            return Ok(());
        }
        Command::List { at } => {
            let mut out = term::out();
            for user in Place::open(at, false)?.list()? {
                writeln!(out, "{}", line(&user))?;
            }
            return Ok(());
        }
        Command::Add { at, name, person, role, knowledge, end, again } => {
            let usual = if person { None } else { Some(APP_DAYS) };
            let days = end.days.or(usual).filter(|_| !end.no_end);
            (at, Order::Add { name, person, role, knowledge, days, again })
        }
        Command::Change { at, name, role, knowledge, end } => {
            let End { days, no_end } = end;
            (at, Order::Change { name, role, knowledge, days, no_end, publish: None })
        }
        Command::Token { at, name } => (at, Order::Token { name }),
        Command::Invite { at, name, end_others } => (at, Order::Invite { name, end_others }),
        Command::Forget { at, name, computer } => (at, Order::Forget { name, computer }),
        #[cfg(unix)]
        Command::Publish { at, name, off } => {
            let (role, knowledge, days) = (None, None, None);
            let publish = Some(!off);
            (at, Order::Change { name, role, knowledge, days, no_end: false, publish })
        }
        Command::Remove { at, name } => (at, Order::Remove { name }),
    };
    let mut place = Place::open(at, true)?;
    let done = place.run(&order)?;
    let mut out = term::out();
    match (&done.token, &done.password, &done.user) {
        (Some(token), ..) => {
            let older = match &order {
                Order::Token { .. } => ". The older one stopped",
                _ => "",
            };
            eprintln!("This is the only time that you see this token{older}:");
            writeln!(out, "{token}")?;
        }
        (_, Some(password), _) => {
            eprintln!(
                "This is the only time that you see this one-time password for '{}'. It works one \
                 time in the next 24 hours:",
                order.name()
            );
            writeln!(out, "{password}")?;
        }
        (_, _, Some(user)) => writeln!(out, "{}", line(user))?,
        _ => writeln!(out, "removed {}", order.name())?,
    }
    let gives = matches!(order, Order::Add { .. } | Order::Change { .. });
    if let Some(user) = done.user.as_ref().filter(|user| gives && is_admin(user))
        && user.knowledge != Knowledge::Add
    {
        eprintln!("'{}' is an admin, who can always use and add the notes of agents", user.name);
    }
    #[cfg(unix)]
    if let Place::File(db) = &place {
        say_stop(db, &order, done.user.as_ref())?;
    }
    Ok(())
}

fn is_admin(user: &Shown) -> bool {
    user.role == Some(super::Role::Admin)
}

/// One user in the list, with a line for each computer.
fn line(user: &Shown) -> String {
    let end = user.last_day.as_ref().map_or("no end".into(), |last| format!("until {last}"));
    let role = user.role.map(super::Role::name).or_else(|| user.database_role.clone());
    let knowledge = match user.knowledge {
        _ if is_admin(user) => "  can use and add notes",
        Knowledge::None => "",
        Knowledge::Use => "  can use notes",
        Knowledge::Add => "  can use and add notes",
    };
    let person = if user.person { "  person" } else { "" };
    let publish = if user.publish { "  can publish live views" } else { "" };
    let used = user.used.as_ref().map(|used| format!("  used or made {used}")).unwrap_or_default();
    let mut text = format!(
        "{}  {}{person}  {end}{used}{knowledge}{publish}",
        user.name,
        role.unwrap_or_default()
    );
    for computer in &user.computers {
        let used = computer.used.as_deref().unwrap_or_default();
        let ended = if computer.has_ended { "  must join again" } else { "" };
        text.push_str(&format!("\n  computer {}  used or made {used}{ended}", computer.name));
    }
    if let Some(until) = &user.can_join_until {
        text.push_str(&format!("\n  one-time password until {until}"));
    }
    text
}

/// Tells how many live views end with the right of a user.
#[cfg(unix)]
fn say_stop(db: &Path, order: &Order, user: Option<&Shown>) -> Result<()> {
    let has_lost = match order {
        Order::Remove { .. } => true,
        Order::Change { publish: Some(is_on), .. } => !is_on,
        Order::Change { .. } => user.is_some_and(|user| user.role.is_none()),
        _ => false,
    };
    if !has_lost {
        return Ok(());
    }
    let name = user.map_or(order.name(), |user| &user.name);
    let views = honk_views::Views::of(db).all()?;
    let is_own =
        |view: &&honk_views::View| view.by.as_deref() == Some(name) && view.stopped.is_none();
    let count = views.iter().filter(is_own).count();
    if count > 0 {
        eprintln!("The server stops its live views within some seconds: {count}");
    }
    Ok(())
}
