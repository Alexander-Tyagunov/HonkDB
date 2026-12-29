//! The folder between the database server and the port for readers.
//!
//! `honk serve` writes finished pages here and never reads one. The program at the port only
//! reads, and has no other way to the data. `ID.view` has one line of JSON, the [`Label`], and then
//! the page. Both are one file, so a page never goes out under the rules of another one.

use std::fs;
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, ensure};
use honk_core::sync_parent;
use honk_plot::MAX_LIVE_PAGE;
use serde::{Deserialize, Serialize};

use crate::files::{open_usual, private, put, remove_if_there};
use crate::{Id, website};

const FORMAT: u32 = 1;
const PAGE: &str = ".view";
/// A page before it takes the place of the old one.
const NEW: &str = ".view.new";
/// The server writes this file again and again while it can stop a view.
const ALIVE: &str = "alive";
const MOST_LABEL: usize = 1 << 10;
/// Without a sign of the server for this time, nobody knows if a view may still be there.
const SILENCE: Duration = Duration::from_secs(3_600);
const SKEW: Duration = Duration::from_secs(5);

/// What the program at the port must know about a page.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    format: u32,
    /// The one website that can show the page inside of its own. Without it, no website can.
    pub website: Option<String>,
    /// From this time on, the page is over. In seconds after 1970-01-01.
    pub until: u64,
}

impl Label {
    /// The label of a page that is good until this second.
    pub fn new(website: Option<String>, until: u64) -> Self {
        Self { format: FORMAT, website, until }
    }

    /// The website goes into a header, so its text must have the exact form.
    fn check(&self) -> Result<()> {
        ensure!(self.format == FORMAT, "the page needs another version of honk");
        let until = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(self.until));
        ensure!(until.is_some_and(|until| SystemTime::now() < until), "the page is too old");
        if let Some(own) = &self.website {
            ensure!(website::origin(own)? == *own, "the website has another form");
        }
        Ok(())
    }
}

/// The folder with the pages.
pub struct Shelf {
    folder: PathBuf,
    /// The user of the database server. On Windows, only the rights of the folder protect it.
    #[cfg(unix)]
    owner: u32,
}

impl Shelf {
    /// Makes a folder for only this user when there is none, and opens it.
    pub fn make(folder: &Path) -> Result<Self> {
        let new = fs::DirBuilder::new();
        #[cfg(unix)]
        let new = {
            let mut new = new;
            new.mode(0o700);
            new
        };
        match new.create(folder) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                return Err(error).with_context(|| format!("cannot make {}", folder.display()));
            }
            _ => {}
        }
        Self::open(folder)
    }

    /// Opens a folder that is there. Only its owner can change it.
    pub fn open(folder: &Path) -> Result<Self> {
        let folder = std::path::absolute(folder)?;
        let data = fs::symlink_metadata(&folder);
        let data = data.with_context(|| format!("cannot read {}", folder.display()))?;
        ensure!(data.is_dir(), "{} is not a folder", folder.display());
        #[cfg(unix)]
        ensure!(
            data.mode() & 0o022 == 0,
            "other users can change {0}. Run: chmod go-w {0}",
            folder.display()
        );
        Ok(Self {
            #[cfg(unix)]
            owner: data.uid(),
            folder,
        })
    }

    fn is_own(&self, data: &fs::Metadata) -> bool {
        #[cfg(unix)]
        return data.uid() == self.owner;
        #[cfg(not(unix))]
        data.is_file()
    }

    /// The label and the page, or an error when no reader may see it.
    pub fn read(&self, id: &Id) -> Result<(Label, Vec<u8>)> {
        let file = open_usual(&self.folder.join(format!("{id}{PAGE}")))?;
        let file = file.context("there is no such page")?;
        ensure!(self.is_own(&file.metadata()?), "the page belongs to another user");
        let most = MOST_LABEL + MAX_LIVE_PAGE;
        let mut text = Vec::new();
        file.take(most as u64 + 1).read_to_end(&mut text)?;
        ensure!(text.len() <= most, "the page is too large");
        let end = text.iter().take(MOST_LABEL).position(|byte| *byte == b'\n');
        let end = end.context("the page has no label")?;
        let page = text.split_off(end + 1);
        let label: Label = serde_json::from_slice(&text)?;
        label.check()?;
        Ok((label, page))
    }

    /// Whether the server still looks at its views. A sign from the future is no sign: it would count for
    /// ever.
    pub fn is_alive(&self) -> bool {
        let Ok(Some(file)) = open_usual(&self.folder.join(ALIVE)) else { return false };
        let Ok(data) = file.metadata() else { return false };
        let Ok(at) = data.modified() else { return false };
        let now = SystemTime::now();
        let age = now.duration_since(at).unwrap_or_else(|_| {
            // The two clocks are one, but its last digits can differ.
            if at < now + SKEW { Duration::ZERO } else { SILENCE }
        });
        self.is_own(&data) && age < SILENCE
    }
}

impl Shelf {
    /// The sign for [`Self::is_alive`].
    pub fn say_alive(&self) -> Result<()> {
        self.replace(&self.folder.join(ALIVE), &self.folder.join("alive.new"), &[])
    }

    /// Replaces a page in one step.
    pub fn write(&self, id: &Id, label: &Label, page: &str) -> Result<()> {
        let mut line = serde_json::to_vec(label)?;
        ensure!(line.len() < MOST_LABEL && page.len() <= MAX_LIVE_PAGE, "the page is too large");
        line.push(b'\n');
        let (path, new) = (format!("{id}{PAGE}"), format!("{id}{NEW}"));
        self.replace(&self.folder.join(path), &self.folder.join(new), &[&line, page.as_bytes()])
    }

    fn replace(&self, path: &Path, new: &Path, parts: &[&[u8]]) -> Result<()> {
        remove_if_there(new)?;
        let file = private().create_new(true).open(new);
        let mut file = file.with_context(|| format!("cannot make {}", new.display()))?;
        // Also with the strict umask of the service. The folder says which group this is.
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(0o640))?;
        for part in parts {
            file.write_all(part)?;
        }
        file.sync_all()?;
        put(new, path)?;
        Ok(sync_parent(path)?)
    }

    /// Removes one page.
    pub fn remove(&self, id: &Id) -> Result<()> {
        remove_if_there(&self.folder.join(format!("{id}{PAGE}"))).map(drop)
    }

    /// Removes the pages that `keep` does not want, and halves of pages from a crash.
    pub fn sweep(&self, keep: impl Fn(&Id) -> bool) -> Result<()> {
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let page = name.strip_suffix(PAGE).and_then(Id::read);
            let is_new = name.strip_suffix(NEW).and_then(Id::read).is_some();
            if is_new || page.is_some_and(|id| !keep(&id)) {
                remove_if_there(&entry.path())?;
            }
        }
        Ok(())
    }
}
