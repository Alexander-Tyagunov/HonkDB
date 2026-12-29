//! The `honk` command: create, import, export and query a database, or serve it to an agent.

mod backup;
mod changes;
mod connections;
mod console;
mod content;
mod describe;
#[cfg(test)]
mod documents;
mod export;
mod field;
mod files;
mod folder;
mod frames;
mod history;
mod image;
mod import;
mod key;
mod lines;
mod log;
mod mcp;
mod memory;
mod names;
mod new_fields;
mod notes;
mod owner;
mod pattern;
mod pool;
mod remote;
mod ring;
mod serve;
mod shell;
mod switch;
mod table;
mod target;
mod term;
#[cfg(test)]
#[path = "../../test_dir.rs"]
mod test_dir;
#[cfg(all(test, windows))]
mod test_windows;
mod token;
mod users;
mod values;
mod views;
mod visible;
mod web;
mod web_view;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use honk_core::{
    DEFAULT_CACHE, Database, Error, InputError, QueryOptions, QueryResult, Snapshot, StoreError,
    Zone, write_json_text,
};
use remote::address::is_remote;
use remote::{RemoteArgs, Task};
use serde_json::{Map, Value as Json};
use target::Target;

/// A small, fast database in one file.
#[derive(Parser)]
#[command(name = "honk", version = env!("HONK_VERSION"), about)]
struct Args {
    #[command(flatten)]
    key: key::KeyArgs,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create an empty database
    New {
        db: PathBuf,
    },
    /// Create a database with about 100,000 records of a shop
    Demo {
        db: PathBuf,
    },
    Import(import::Args),
    Export(export::Args),
    /// Show the collections, fields, links and indexes
    Describe {
        /// The file, or the address of a server: saved:NAME, <ssh://HOST> or <http://127.0.0.1:7600>
        db: PathBuf,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Read the complete file and report damage in pages, records, indexes and links
    Check {
        db: PathBuf,
    },
    /// Copy the database to a new file and check the copy
    Backup {
        db: PathBuf,
        #[arg(value_parser = crate::remote::local())]
        to: PathBuf,
    },
    /// Check a backup and make a database from it
    Restore {
        backup: PathBuf,
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// Replace an existing database. It is kept as DB.before-restore
        #[arg(long)]
        replace: bool,
    },
    /// Write the database again: in the newest file format, and as small as possible
    ///
    /// The earlier file does not change. It is kept as DB.before-upgrade.
    #[command(visible_alias = "compact")]
    Upgrade {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
    /// Show the rules of another version that this one refuses, or remove them
    ///
    /// For a database that does not open because this version refuses one of its rules, and for roles
    /// that do not work.
    Repair {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// Remove them. The earlier file is kept as DB.before-repair
        #[arg(long)]
        remove: bool,
    },
    /// Run one query in HonkQuery and print JSON
    Query {
        /// The file, or the address of a server: saved:NAME, <ssh://HOST> or <http://127.0.0.1:7600>
        db: PathBuf,
        query: String,
        /// Return at most this number of rows
        #[arg(long, default_value_t = usize::MAX, hide_default_value = true)]
        max_rows: usize,
        /// Use this time zone, and not the one of the database, for example Europe/Berlin
        #[arg(long)]
        zone: Option<String>,
        /// The values for the names with $ in the query, as JSON: '{"status": "paid"}'
        #[arg(long)]
        params: Option<String>,
        #[command(flatten)]
        access: owner::AccessArgs,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    Pattern(pattern::Args),
    Docs(mcp::docs::Args),
    /// Show the time zone of the database, or set it, for example Europe/Berlin
    Zone {
        db: PathBuf,
        zone: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show the triggers, or set or remove one. A trigger writes after a write, in the same change
    Trigger(owner::TriggerArgs),
    /// Show the scheduled actions, or set, try or remove one. Only honk serve runs them
    Schedule(owner::ScheduleArgs),
    /// Show the roles, or set or remove one. A role permits only some collections and records
    ///
    /// To hide records by a word in a text, use contains. In a pattern, write [\s\S]* and not .*,
    /// which stops at the end of a line.
    Role(owner::RoleArgs),
    /// Add a field to a collection that exists, or give a field another name
    #[command(subcommand)]
    Field(field::Command),
    /// Give a collection another name
    #[command(subcommand)]
    Collection(field::CollectionCommand),
    /// Change the schema of a database that is too large for a change through the server
    #[command(subcommand)]
    Schema(owner::SchemaCommand),
    /// Find, save and delete notes that people and agents keep in the database
    #[command(subcommand)]
    Memory(memory::Command),
    /// Keep the content of a website in the database, and write the site to a folder
    #[command(subcommand)]
    Content(content::Command),
    /// Show who changed what and when, as JSON
    History(owner::HistoryArgs),
    /// Take back a change. Its number is in the history
    Undo {
        db: PathBuf,
        change: u64,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Delete a record for ever, with all its earlier states in the history
    Purge(owner::PurgeArgs),
    /// Put a file in a record, or save the one of a record
    #[command(subcommand)]
    File(files::Command),
    /// Insert, update or delete records with one line of HonkQuery, and print JSON
    ///
    /// One command can change at most 100,000 records, and all of them are saved or none.
    Write(owner::WriteArgs),
    /// Query and change a database interactively, and make collections
    Shell {
        /// The file, or the address of a server: saved:NAME, <ssh://HOST> or <http://127.0.0.1:7600>
        db: PathBuf,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Serve a database to an agent over MCP on the standard input and output
    Mcp {
        db: PathBuf,
        /// Let the agent add, change and delete records
        #[arg(long)]
        allow_writes: bool,
        /// The address of the web app, for example <https://localhost:7700>. A citation from the documents
        /// is then a link that opens the section there. It needs `honk web` with --tls-cert
        #[arg(long, value_name = "ADDRESS")]
        web_address: Option<mcp::docs::WebAddress>,
        #[command(flatten)]
        access: owner::AccessArgs,
    },
    /// Serve a database to many clients over HTTP and MCP
    Serve(serve::Args),
    /// Give people a web page for a database that `honk serve` has open
    Web(web::Args),
    /// Holds `ssh` for the commands with <ssh://HOST>, which start this themselves
    #[command(hide = true)]
    #[cfg(unix)]
    SshGuard(remote::tunnel::Guard),
    /// Connects the desktop app with <ssh://HOST>. Only the app starts this
    #[command(hide = true)]
    AppLink(remote::link::Args),
    /// Opens the key ring for the desktop app. Only the app starts this
    #[command(hide = true)]
    AppRing,
    /// Open the Web view of a database: the web app in the browser of this computer, without an account
    WebView(web_view::Args),
    /// Reads or writes one file for `honk web`, which starts this itself
    #[command(hide = true)]
    WebFile {
        work: web::files::Work,
    },
    /// Make, show and remove the accounts for `honk web`
    #[command(subcommand)]
    WebAccount(web::accounts::Command),
    /// Show live charts in the pages of other websites, only on this computer
    #[command(subcommand)]
    Frames(frames::Command),
    /// Show live views of a database to other people, at a port that has no way to the data
    #[command(subcommand)]
    Views(views::Command),
    /// Encrypt a database, and make or change its password or key file
    #[command(subcommand)]
    Key(key::Command),
    /// Join a database on another computer, and keep its keys in a key ring with one password
    #[command(subcommand)]
    Login(ring::commands::Command),
    /// Save, show, open and remove connections to servers, the same ones as in the desktop app
    #[command(subcommand)]
    Connection(connections::Command),
    /// Add, show, change and remove the users of `honk serve`
    #[command(subcommand)]
    User(users::Command),
}

impl Command {
    /// The database is on another computer, and the command can work with it.
    fn is_remote(&self) -> bool {
        match self {
            Self::Describe { db, .. } | Self::Query { db, .. } | Self::Shell { db, .. } => {
                is_remote(db)
            }
            Self::Zone { db, .. } | Self::Undo { db, .. } => is_remote(db),
            Self::Export(args) => is_remote(&args.db),
            Self::Import(args) => is_remote(&args.db),
            Self::Write(args) => is_remote(&args.db),
            Self::Trigger(args) => is_remote(&args.db),
            Self::Schedule(args) => is_remote(&args.db),
            Self::Role(args) => is_remote(&args.db),
            Self::Purge(args) => is_remote(&args.db),
            Self::Field(command) => is_remote(command.db()),
            Self::Collection(command) => is_remote(command.db()),
            Self::Memory(command) => is_remote(command.db()),
            Self::Content(command) => is_remote(command.db()),
            Self::File(command) => is_remote(command.db()),
            Self::Schema(owner::SchemaCommand::Apply { db, .. }) => is_remote(db),
            Self::History(args) => is_remote(&args.db),
            Self::User(command) => is_remote(command.db()),
            Self::WebView(args) => args.dbs.iter().all(|db| is_remote(db)),
            Self::AppLink(_) => true,
            _ => false,
        }
    }
}

fn main() -> ExitCode {
    if let Some(code) = remote::asks::answer_ssh() {
        return code;
    }
    let Args { key, command } = Args::parse();
    let is_new = matches!(command, Command::New { .. } | Command::Demo { .. });
    let is_remote = command.is_remote();
    // These need no database, and the variable can name a file that `key new` must write.
    let needs_key = !is_remote
        && !matches!(
            command,
            Command::Key(key::Command::New { .. })
                | Command::User(_)
                | Command::Login { .. }
                | Command::Connection(_)
                | Command::Web(_)
                | Command::WebAccount(_)
                | Command::WebFile { .. }
                | Command::Frames { .. }
                | Command::Views { .. }
        );
    let needs_key = needs_key
        && match &command {
            #[cfg(unix)]
            Command::SshGuard(_) => false,
            Command::WebView(args) => !args.is_many(&key),
            _ => true,
        };
    let loaded = match (needs_key, is_remote) {
        (true, _) => key.load(is_new),
        (_, true) => key.refuse(),
        _ => Ok(()),
    };
    match loaded.and_then(|()| run(command, &key)) {
        Ok(code) => code,
        // The reader closed the pipe, for example `honk export ... | head`.
        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            // The text can have parts of a file, which must not control the terminal.
            eprintln!("error: {}", term::one_line(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

fn run(command: Command, key: &key::KeyArgs) -> Result<ExitCode> {
    match command {
        Command::New { db } => {
            create(&db)?;
            term::line(format_args!("created {}", db.display()))?;
        }
        Command::Demo { db } => create_demo(&db)?,
        Command::Import(args) => import::run(&args)?,
        Command::Export(args) => export::run(&args)?,
        #[cfg(unix)]
        Command::SshGuard(args) => return remote::tunnel::guard(&args),
        Command::AppLink(args) => return remote::link::run(&args),
        Command::AppRing => return ring::for_app::run(),
        Command::Describe { db, remote } => {
            if let Some(place) = remote.place(&db)? {
                return remote::run(place, Task::Describe);
            }
            write!(term::out(), "{}", describe::text(&open(&db)?.read()?, true)?)?;
        }
        Command::Check { db } => check(&db)?,
        Command::Backup { db, to } => backup::backup(&open(&db)?, &to)?,
        Command::Restore { backup, db, replace } => {
            backup::restore(&open(&backup)?, &db, replace)?;
        }
        Command::Upgrade { db } => backup::upgrade(&db)?,
        Command::Repair { db, remove } => backup::repair(&db, remove)?,
        Command::Query { db, query, max_rows, zone, params, access, remote } => {
            if let Some(place) = remote.place(&db)? {
                if access.is_given() {
                    bail!("--role does not work with a server. The token has its own role");
                }
                let (zone, params) = (zone.as_deref(), params.as_deref());
                let task = Task::Query { query: &query, max_rows, zone, params };
                return remote::run(place, task);
            }
            let params = params.map(|text| serde_json::from_str(&text)).transpose();
            let params = params.context("--params is not a JSON object")?.unwrap_or_default();
            let view = open(&db)?.read_for(&access.sight())?;
            return print_answer(answer(&view, &query, max_rows, zone.as_deref(), &params));
        }
        Command::Pattern(args) => return pattern::run(args),
        Command::Docs(args) => {
            for line in args.run()?.lines() {
                term::line(format_args!("{line}"))?;
            }
        }
        Command::Zone { db, zone, remote } => {
            owner::zone(&mut Target::open(&db, &remote, open)?, zone.as_deref())?;
        }
        Command::Trigger(command) => command.run(open)?,
        Command::Schedule(command) => command.run(open)?,
        Command::Role(command) => command.run(open)?,
        Command::Field(command) => command.run(open)?,
        Command::Collection(command) => command.run(open)?,
        Command::Schema(command) => command.run(open)?,
        Command::Memory(command) => command.run(open)?,
        Command::Content(command) => command.run(open)?,
        Command::History(command) => command.run(open)?,
        Command::Undo { db, change, remote } => {
            owner::undo(&mut Target::open(&db, &remote, open)?, change)?;
        }
        Command::Purge(command) => command.run(open)?,
        Command::Write(command) => return command.run(open),
        Command::File(command) => command.run(open)?,
        Command::Shell { db, remote } => {
            let mut target = Target::open(&db, &remote, |path| {
                open(path).map_err(|error| match error.downcast_ref() {
                    Some(Error::Store(StoreError::Locked)) => error.context(
                        "an app or a server has this database open. For a server on this computer, use \
                         its address: honk shell unix:DIR with --socket DIR of the server, or \
                         honk shell http://127.0.0.1:7600",
                    ),
                    _ => error,
                })
            })?;
            let next = match target.address() {
                Some(address) => {
                    let name = address.name();
                    let user = target.login().map(|user| format!(" as {user}")).unwrap_or_default();
                    term::line(format_args!(
                        "Connected to {name}{user}. A change is saved at once."
                    ))?;
                    shell::run(&mut target, &name, &format!("{name}> "))?
                }
                None => shell::run(&mut target, &db.display().to_string(), "honk> ")?,
            };
            drop(target);
            if let Some(next) = next {
                return next.start();
            }
        }
        Command::Mcp { db, allow_writes, web_address, access } => {
            mcp::run(open(&db)?, db, allow_writes, access.sight(), web_address)?;
        }
        Command::Serve(args) => {
            serve::run(args, open_with_cache)?;
        }
        Command::Key(command) => key::run(command)?,
        Command::User(command) => users::run(command)?,
        Command::Connection(connections::Command::Open { name }) => {
            let db = PathBuf::from(format!("{}{name}", remote::address::SAVED));
            return run(Command::Shell { db, remote: RemoteArgs::default() }, key);
        }
        Command::Connection(command) => connections::run(command)?,
        Command::Login(command) => ring::commands::run(command)?,
        Command::Web(args) => web::run(args)?,
        Command::WebAccount(command) => web::accounts::run(command)?,
        Command::WebView(args) => return web_view::run(&args, key, open_with_cache),
        Command::Frames(command) => frames::run(command)?,
        Command::Views(command) => views::run(&command)?,
        Command::WebFile { work } => return Ok(web::files::run(work)),
    }
    Ok(ExitCode::SUCCESS)
}

fn create_demo(path: &Path) -> Result<()> {
    let start = Instant::now();
    let records = honk_import::demo::fill(&create(path)?)?;
    let path = path.display();
    writeln!(
        term::out(),
        "created {path} with {records} records in {:.2} s. Try:\n  \
         honk query {path} 'orders | sort -total | take 3 | select id, customer.name, total'\n  \
         honk shell {path}",
        start.elapsed().as_secs_f64()
    )?;
    Ok(())
}

fn create(path: &Path) -> Result<Database> {
    remote::refuse(path)?;
    Database::create_with_history_as(path, key::secret())
        .with_context(|| format!("cannot create {}", path.display()))
}

fn open(path: &Path) -> Result<Database> {
    open_with_cache(path, DEFAULT_CACHE)
}

fn open_with_cache(path: &Path, cache: usize) -> Result<Database> {
    remote::refuse(path)?;
    let db = key::explain(path, Database::open_as(path, key::secret(), cache))?;
    if db.is_recovered() {
        eprintln!(
            "warning: one of the two meta pages of {} is damaged. After a power cut this is normal. \
             If there was none, the last change can be missing: check your disk.",
            path.display()
        );
    }
    Ok(db)
}

fn check(path: &Path) -> Result<()> {
    let start = Instant::now();
    let db = open(path)?;
    let report = db.check()?;
    term::line(format_args!(
        "no damage: {} records, {} index entries, {} pages in use and {} free, in {:.2} s",
        report.records,
        report.index_entries,
        report.live_pages,
        report.free_pages,
        start.elapsed().as_secs_f64()
    ))?;
    let view = db.read()?;
    if view.catalog().has_content() {
        let content = honk_content::check(&view)?;
        term::line(format_args!(
            "the website content is right: {} documents with {} blocks, and {} versions",
            content.documents, content.blocks, content.versions
        ))?;
    }
    let broken = view.catalog().broken_roles();
    for role in &broken {
        term::line(format_args!("does not work: {}", role.reason))?;
    }
    if !broken.is_empty() {
        term::line(format_args!(
            "the clients of such a role get nothing. Correct or remove it with honk role"
        ))?;
    }
    Ok(())
}

fn answer(
    view: &Snapshot,
    query: &str,
    max_rows: usize,
    zone: Option<&str>,
    params: &Map<String, Json>,
) -> honk_core::Result<QueryResult> {
    let zone = zone.map(Zone::find).transpose()?;
    let params = mcp::params(params, zone, view)?;
    view.query(query, &QueryOptions { max_rows, zone, params, ..QueryOptions::default() })
}

fn print_answer(answer: honk_core::Result<QueryResult>) -> Result<ExitCode> {
    match answer {
        Ok(result) => {
            // The same JSON as from the server, so that a script works with both.
            let text = result.into_exact_json_within(usize::MAX).unwrap_or_default();
            term::line(format_args!("{text}"))?;
            Ok(ExitCode::SUCCESS)
        }
        Err(Error::Input(error)) => {
            term::line(format_args!("{}", error_json(&error)))?;
            Ok(ExitCode::FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

/// Writes an input error as JSON in the form of the server. It has the place in the query and the
/// position of the change when they are known.
fn error_json(error: &InputError) -> String {
    let mut out = format!("{{\"error\":{{\"code\":\"{}\",\"message\":", error.code_name());
    write_json_text(&error.message, &mut out);
    if let Some(hint) = &error.hint {
        out.push_str(",\"hint\":");
        write_json_text(hint, &mut out);
    }
    if let Some(span) = &error.span {
        out.push_str(&format!(",\"start\":{},\"end\":{}", span.start, span.end));
    }
    if let Some(position) = error.position {
        out.push_str(&format!(",\"position\":{position}"));
    }
    out.push_str("}}");
    out
}
