//! The `content` command: the content of a website, and its files in a folder.

#[cfg(unix)]
mod site;

use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result, ensure};
use honk_content::{Ask, answer};
use honk_core::{Database, QueryOptions};
use serde_json::{Value as Json, json};

use crate::remote::RemoteArgs;
use crate::serve::limits::MAX_RESPONSE;
use crate::target::Target;
use crate::term;
use crate::values::Form;
#[cfg(unix)]
use crate::web::upstream::Call;

/// The commands of `honk content`.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Make the collections for the types, documents, blocks, pictures and versions of a website
    Create {
        db: PathBuf,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Add what the website content of an earlier version of HonkDB does not have. It can run again, and then
    /// changes only what is wrong
    Upgrade {
        db: PathBuf,
        /// Show what it would do, but save nothing
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Read types, documents, blocks and versions as JSON
    Read {
        db: PathBuf,
        /// What to read as JSON, such as '{"ask": "documents"}' or '{"ask": "outline", "path": "index"}'
        ask: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Change types and drafts, or publish: a file with a JSON list of changes
    Write {
        db: PathBuf,
        /// The same list as in a request to a server: [{"op": "publish", ...}, ...]. honk docs has all
        /// operations. Use - for the standard input
        changes: PathBuf,
        /// Check the changes and show what they do, but save nothing
        #[arg(long)]
        dry_run: bool,
        /// Why, for the history
        #[arg(long)]
        reason: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Write the published version of the website to a folder: HTML, JSON, pictures and fonts.
    /// It changes nothing in the database. The operation publish of honk content write makes a new version
    Publish(Publish),
}

#[derive(clap::Args)]
#[cfg_attr(not(unix), allow(dead_code, reason = "the command works only on Unix"))]
pub struct Publish {
    pub db: PathBuf,
    /// A new folder, or one from an earlier run. Files that this command did not write stay there
    #[arg(long, value_name = "FOLDER")]
    pub to: PathBuf,
    /// The address of the site, for example <https://example.com>. A link to a page then shows its picture
    /// on other sites
    #[arg(long, value_name = "ADDRESS")]
    pub origin: Option<String>,
    /// Write this version, and not the one that visitors see
    #[arg(long = "site-version", value_name = "ID")]
    pub version: Option<u64>,
    /// Stop when the site has more than this many megabytes. The folder then stays as it was
    #[arg(long, value_name = "MB", default_value_t = 1000)]
    pub max_size: u64,
    #[command(flatten)]
    pub remote: RemoteArgs,
}

impl Command {
    pub fn db(&self) -> &Path {
        let (Self::Create { db, .. }
        | Self::Upgrade { db, .. }
        | Self::Read { db, .. }
        | Self::Write { db, .. }
        | Self::Publish(Publish { db, .. })) = self;
        db
    }

    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Create { db, remote } => {
                let change = json!({ "op": "create_content" });
                Target::open(&db, &remote, open)?.send(&change, false, Form::default())?;
                Ok(term::line(format_args!("made the collections for the website content"))?)
            }
            Self::Upgrade { db, dry_run, remote } => {
                let body = json!({ "changes": [{ "op": "upgrade_content" }], "dry_run": dry_run });
                let answer = Target::open(&db, &remote, open)?.save(&body, Form::default())?;
                let answer = answer.map_err(|refusal| refusal.error)?;
                Ok(term::line(format_args!("{}", answer.trim_end()))?)
            }
            Self::Read { db, ask, remote } => {
                let ask: Json = serde_json::from_str(&ask).context("the question is not JSON")?;
                let answer = Target::open(&db, &remote, open)?.content(&ask)?;
                Ok(term::line(format_args!("{answer}"))?)
            }
            Self::Write { db, changes, dry_run, reason, remote } => {
                let text = if changes == Path::new("-") {
                    io::read_to_string(io::stdin())
                } else {
                    fs::read_to_string(&changes)
                };
                let text = text.with_context(|| format!("cannot read {}", changes.display()))?;
                let list: Json = serde_json::from_str(&text).context("the changes are not JSON")?;
                ensure!(list.is_array(), "write the changes as a list: [{{\"op\": ...}}]");
                let body = json!({ "changes": list, "reason": reason, "dry_run": dry_run });
                let answer = Target::open(&db, &remote, open)?.save(&body, Form::default())?;
                let answer = answer.map_err(|refusal| refusal.error)?;
                Ok(term::line(format_args!("{}", answer.trim_end()))?)
            }
            Self::Publish(args) => args.run(open),
        }
    }
}

impl Target {
    /// Asks for a part of the website content.
    fn content(&mut self, ask: &Json) -> Result<Json> {
        match self {
            Self::File(db) => {
                let ask: Ask = serde_json::from_value(ask.clone())?;
                Ok(answer(&db.read()?, &ask, MAX_RESPONSE, &QueryOptions::default())?)
            }
            #[cfg(unix)]
            Self::Remote(client) => {
                let text = client.get(Call::Content, ask.to_string().as_bytes())?;
                serde_json::from_str(&text).context("the server answered in another form")
            }
        }
    }
}

#[cfg(not(unix))]
impl Publish {
    fn run(self, _: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        anyhow::bail!("honk content publish works only on macOS and Linux")
    }
}

#[cfg(unix)]
mod publish {
    use std::collections::BTreeSet;
    use std::path::Path;

    use anyhow::{Context, Result, ensure};
    use honk_content::json_for_page;
    use honk_core::Database;
    use serde_json::{Value as Json, json};

    use super::Publish;
    use super::site::Site;
    use crate::files::Place;
    use crate::target::Target;
    use crate::term;

    impl Target {
        fn bytes(&mut self, place: &Place) -> Result<Vec<u8>> {
            Ok(match self {
                Self::File(db) => place.read(&db.read()?)?.1,
                Self::Remote(client) => client.file(place)?.to_vec(),
            })
        }
    }

    impl Publish {
        pub(super) fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
            let mut from = Target::open(&self.db, &self.remote, open)?;
            let mut site = Site::open(&self.to, self.max_size.saturating_mul(1_000_000))?;
            let mut ask = json!({ "ask": "pages", "version": self.version, "origin": self.origin });
            let (mut pages, mut media) = (Vec::new(), BTreeSet::new());
            let (version, sha256, count) = loop {
                let mut part = from.content(&ask)?;
                let next = part["next"]["after"].take();
                let Json::Array(list) = part["pages"].take() else {
                    anyhow::bail!("the server answered in another form");
                };
                for mut page in list {
                    let path = page["path"].as_str().context("a page has no path")?.to_owned();
                    let mut names = Vec::new();
                    if let Some(html) = take(&mut page, "html") {
                        let html = html.as_str().context("a page has a wrong form")?.to_owned();
                        names.push(format!("{path}.html"));
                        site.add(&names[0], html.as_bytes())?;
                    }
                    let files = take(&mut page, "files").unwrap_or_default();
                    for (name, place) in files.as_object().into_iter().flatten() {
                        // Many pages can have the same picture.
                        if media.insert(name.clone()) && !site.has_media(name)? {
                            site.add(name, &from.bytes(&serde_json::from_value(place.clone())?)?)?;
                        }
                    }
                    let name = format!("{path}.json");
                    // A website puts this file into a script of its page.
                    site.add(&name, json_for_page(&page.to_string()).as_bytes())?;
                    names.push(name);
                    pages.push(json!({
                        "document": page["document"], "path": path, "address": page["address"],
                        "sha256": page["sha256"], "files": names,
                    }));
                }
                // All parts come from this version, also when somebody publishes now.
                ask["version"] = part["version"].clone();
                if next.is_null() {
                    break (part["version"].take(), part["sha256"].take(), part["count"].as_u64());
                }
                ensure!(ask["after"] != next, "the server sends the same part again");
                ask["after"] = next;
            };
            ensure!(count == Some(pages.len() as u64), "the server did not send all pages");
            let number = pages.len();
            let done = site.finish(json!({
                "format": 1, "version": version, "sha256": sha256, "origin": self.origin,
                "pages": pages,
            }))?;
            Ok(term::line(format_args!(
                "version {version} is in {}: {number} pages, {} new or changed files, {} removed",
                self.to.display(),
                done.written,
                done.removed
            ))?)
        }
    }

    fn take(page: &mut Json, name: &str) -> Option<Json> {
        page.as_object_mut()?.remove(name)
    }
}
