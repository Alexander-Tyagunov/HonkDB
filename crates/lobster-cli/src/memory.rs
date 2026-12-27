//! The `memory` command: the owner reads and writes notes.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use lobster_core::Database;
use serde_json::json;

use crate::remote::RemoteArgs;
use crate::remote::address::is_remote;
use crate::target::Target;
use crate::values::Form;
#[cfg(unix)]
use crate::web::upstream::Call;
use crate::{notes, owner, term};

/// The commands of `lobster memory`.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Make the collection for the notes. The first note also makes it, with the name memories
    Create {
        db: PathBuf,
        /// Use this name, for a database that has a collection memories already
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Find notes, and print them as JSON. Without words: the pinned ones, then the newest
    Recall(Recall),
    /// Save a note
    Remember(Remember),
    /// Delete a note. The history keeps it: lobster purge removes it for ever
    Forget {
        db: PathBuf,
        id: u64,
        /// The version that you read with recall. When the note has another one now, it stays. With
        /// <ssh://HOST> this is necessary, because others can write at the same time
        #[arg(long, value_name = "VERSION")]
        note_version: Option<u64>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

#[derive(clap::Args)]
pub struct Recall {
    db: PathBuf,
    /// The words to look for
    text: Option<String>,
    /// Only the note with exactly this topic
    #[arg(long)]
    topic: Option<String>,
    /// Only notes about this collection
    #[arg(long, value_name = "COLLECTION")]
    about: Option<String>,
    /// Start at the record of this collection with this id: its notes, the ones of the records that it
    /// links to, of its collection, and of the complete database
    #[arg(long, value_name = "ID", requires = "about")]
    record: Option<u64>,
    /// Only the note with this id. Use it up to 50 times
    #[arg(long = "id", value_name = "ID")]
    ids: Vec<u64>,
    /// Also show how the recall found the notes
    #[arg(long)]
    steps: bool,
    /// Also the notes of this space, such as user:42
    #[arg(long)]
    space: Option<String>,
    /// Only pinned notes
    #[arg(long)]
    pinned: bool,
    /// Also notes of clients with a role of the database
    #[arg(long)]
    from_others: bool,
    /// Show at most this many notes, up to 50
    #[arg(long, default_value_t = 20)]
    limit: usize,
    #[command(flatten)]
    remote: RemoteArgs,
}

#[derive(clap::Args)]
pub struct Remember {
    db: PathBuf,
    /// A short name for the one thing that the note is about
    topic: String,
    text: String,
    /// Other words that somebody could search for
    #[arg(long, value_name = "WORDS")]
    also: Option<String>,
    /// The collection that the note is about
    #[arg(long, value_name = "COLLECTION")]
    about: Option<String>,
    /// The record of this collection that the note is about
    #[arg(long, value_name = "ID", requires = "about")]
    record: Option<u64>,
    /// For one user, team or task, such as user:42
    #[arg(long)]
    space: Option<String>,
    /// Where you have this from
    #[arg(long)]
    source: Option<String>,
    /// Show it to each agent that reads the schema
    #[arg(long)]
    pinned: bool,
    /// Nobody gets the note after this date or time
    #[arg(long, value_name = "TIME")]
    until: Option<String>,
    /// The id of a note that belongs to this one. Use it up to 8 times
    #[arg(long = "link", value_name = "ID")]
    links: Vec<u64>,
    /// A record that shows why the note is true, such as orders/17. Use it up to 8 times
    #[arg(long = "cite", value_name = "COLLECTION/ID")]
    cites: Vec<String>,
    /// The version of the note that this one replaces
    #[arg(long, value_name = "VERSION")]
    replaces: Option<u64>,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl Command {
    pub fn db(&self) -> &Path {
        match self {
            Self::Create { db, .. } | Self::Forget { db, .. } => db,
            Self::Recall(args) => &args.db,
            Self::Remember(args) => &args.db,
        }
    }

    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Create { db, name, remote } => {
                let change = json!({ "op": "create_memory", "collection": name });
                Target::open(&db, &remote, open)?.send(&change, false, Form::default())?;
                term::line(format_args!("made the memory"))?;
            }
            Self::Recall(Recall {
                db,
                text,
                topic,
                about,
                record,
                ids,
                steps,
                space,
                pinned,
                from_others,
                limit,
                remote,
            }) => {
                let limit = Some(limit);
                let max_bytes = Some(usize::MAX);
                let request = notes::Request {
                    text,
                    vector: None,
                    topic,
                    about,
                    record,
                    ids,
                    steps,
                    space,
                    pinned,
                    from_others,
                    limit,
                    max_bytes,
                };
                let text = match Target::open(&db, &remote, open)? {
                    Target::File(db) => notes::answer(&request.find(&db.read()?)?, Form::default()),
                    #[cfg(unix)]
                    Target::Remote(mut client) => {
                        client.get(Call::Recall, request.json().as_bytes())?
                    }
                };
                term::line(format_args!("{}", text.trim_end()))?;
            }
            Self::Remember(Remember {
                db,
                topic,
                text,
                also,
                about,
                record,
                space,
                source,
                pinned,
                until,
                links,
                cites,
                replaces,
                remote,
            }) => {
                let change = json!({
                    "op": "remember", "topic": topic, "text": text, "also": also, "about": about,
                    "record": record, "cites": cites, "space": space, "source": source, "pinned": pinned.then_some(true), "until": until,
                    "links": links, "replaces": replaces,
                });
                let saved =
                    Target::open(&db, &remote, open)?.send(&change, false, Form::default())?;
                term::line(format_args!("{}", saved["notes"][0]))?;
            }
            Self::Forget { db, id, note_version, remote } => {
                if is_remote(&db) && note_version.is_none() {
                    bail!("read the note with recall, and give its version with --note-version");
                }
                match Target::open(&db, &remote, open)? {
                    Target::File(db) => db.change(move |writer| {
                        writer.sign(owner::BY, None);
                        writer.forget(id, note_version, true)
                    })?,
                    #[cfg(unix)]
                    mut target @ Target::Remote(_) => {
                        let change = json!({ "op": "forget", "id": id.to_string(), "version": note_version });
                        target.send(&change, false, Form::default())?;
                    }
                }
                term::line(format_args!("deleted the note {id}"))?;
            }
        }
        Ok(())
    }
}
