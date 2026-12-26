//! The `memory` command: the owner reads and writes notes.

use std::path::{Path, PathBuf};

use anyhow::Result;
use lobster_core::Database;
use serde_json::{Value as Json, json};

use crate::changes::Changes;
use crate::values::Form;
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
    },
    /// Find notes, and print them as JSON. Without words: the pinned ones, then the newest
    Recall(Recall),
    /// Save a note
    Remember(Remember),
    /// Delete a note. The history keeps it: lobster purge removes it for ever
    Forget { db: PathBuf, id: u64 },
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
    /// The version of the note that this one replaces
    #[arg(long, value_name = "VERSION")]
    replaces: Option<u64>,
}

impl Command {
    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Create { db, name } => {
                send(&open(&db)?, &json!({ "op": "create_memory", "collection": name }))?;
                term::line(format_args!("made the memory"))?;
            }
            Self::Recall(Recall { db, text, topic, about, space, pinned, from_others, limit }) => {
                let limit = Some(limit);
                let max_bytes = Some(usize::MAX);
                let request = notes::Request {
                    text,
                    vector: None,
                    topic,
                    about,
                    space,
                    pinned,
                    from_others,
                    limit,
                    max_bytes,
                };
                let found = request.find(&open(&db)?.read()?)?;
                term::line(format_args!("{}", notes::answer(&found, Form::default())))?;
            }
            Self::Remember(Remember {
                db,
                topic,
                text,
                also,
                about,
                space,
                source,
                pinned,
                until,
                links,
                replaces,
            }) => {
                let saved = send(
                    &open(&db)?,
                    &json!({
                        "op": "remember", "topic": topic, "text": text, "also": also, "about": about,
                        "space": space, "source": source, "pinned": pinned.then_some(true), "until": until,
                        "links": links, "replaces": replaces,
                    }),
                )?;
                term::line(format_args!("{}", saved["notes"][0]))?;
            }
            Self::Forget { db, id } => {
                open(&db)?.change(move |writer| {
                    writer.sign(owner::BY, None);
                    writer.forget(id, None, true)
                })?;
                term::line(format_args!("deleted the note {id}"))?;
            }
        }
        Ok(())
    }
}

/// Sends the operation as a client does, and returns the answer.
fn send(db: &Database, change: &Json) -> Result<Json> {
    let changes: Changes = serde_json::from_value(json!({ "changes": [change] }))?;
    let answer = changes.save_as(db, owner::author(), Form::default())?;
    Ok(serde_json::from_str(&answer)?)
}
