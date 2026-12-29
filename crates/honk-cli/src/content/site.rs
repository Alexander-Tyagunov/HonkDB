//! The files of a website in a folder.
//!
//! All new files first go to [`NEW`] in the same folder, so an error leaves the site as it was. Then each
//! one moves to its place, and the list of files comes last.
//!
//! No step follows a link in the folder: each folder is opened from the one around it. Every name is a
//! safe one, also when it comes from a server or from the list in the folder. The command replaces and
//! removes only files that an earlier run wrote. Their names are in the list, and during a change also in
//! a second list in [`NEW`], so that the next run can go on after a power cut.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use aws_lc_rs::digest;
use honk_content::{MEDIA, check_path, json_for_page};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use folder::Folder;

use crate::token::hex;

#[cfg_attr(unix, path = "folder.rs")]
#[cfg_attr(windows, path = "folder_windows.rs")]
mod folder;

/// The list of all files. No document can have this name, because a path has no dot.
pub const LIST: &str = "content.list.json";
/// The folder for files that are not in their place yet.
const NEW: &str = ".honk-new";
/// The most bytes of a list.
const MAX_LIST: u64 = 256 << 20;

/// A file in the list.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Listed {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct List {
    files: Vec<Listed>,
}

/// What a run did.
pub struct Done {
    pub written: usize,
    pub removed: usize,
}

pub struct Site {
    path: PathBuf,
    root: Folder,
    new: Folder,
    /// The names of the files that an earlier run wrote.
    own: BTreeSet<String>,
    /// All files of the new site.
    files: BTreeMap<String, Listed>,
    /// The new content of a file is in [`NEW`] with this number.
    staged: BTreeMap<String, usize>,
    left: u64,
}

impl Site {
    /// Opens the folder, or makes it. `most` is the largest size of all files together.
    pub fn open(path: &Path, most: u64) -> Result<Self> {
        let shown = || format!("cannot use the folder {}", path.display());
        match fs::create_dir(path) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                return Err(error).with_context(shown);
            }
            _ => {}
        }
        let root = Folder::open(path).with_context(shown)?;
        let root =
            root.with_context(|| format!("another command writes to {} now", path.display()))?;
        let new = root.inner(NEW, true).with_context(shown)?.context("there is no folder")?;
        let mut own = BTreeSet::new();
        for (folder, name) in [(&root, LIST), (&new, LIST)] {
            if let Some(content) = folder
                .read(name, MAX_LIST)
                .with_context(|| format!("cannot read {name} in {}", path.display()))?
            {
                let list: List = serde_json::from_slice(&content).with_context(|| {
                    format!("{name} in {} is not from this command", path.display())
                })?;
                for file in list.files {
                    check_name(&file.name)?;
                    own.insert(file.name);
                }
            }
        }
        let site = Self {
            path: path.to_owned(),
            root,
            new,
            own,
            files: BTreeMap::new(),
            staged: BTreeMap::new(),
            left: most,
        };
        site.clean().with_context(shown)?;
        Ok(site)
    }

    /// Removes the files of a run that did not end. The second list stays.
    fn clean(&self) -> Result<()> {
        for name in self.new.names()? {
            if name.bytes().all(|b| b.is_ascii_digit()) {
                self.new.remove(&name)?;
            }
        }
        Ok(())
    }

    /// Returns `true` when the folder has this picture or font already. Its name is its SHA-256.
    pub fn has_media(&mut self, name: &str) -> Result<bool> {
        check_name(name)?;
        let Some(content) = self.there(name)? else { return Ok(false) };
        let sha256 = sha256(&content);
        if !is_media(name, &sha256) {
            return Ok(false);
        }
        self.list(name, content.len(), sha256)?;
        Ok(true)
    }

    /// Adds a file of the site.
    pub fn add(&mut self, name: &str, content: &[u8]) -> Result<()> {
        check_name(name)?;
        let sha256 = sha256(content);
        ensure!(
            !in_media(name) || is_media(name, &sha256),
            "the server sent another file for {name}"
        );
        self.list(name, content.len(), sha256.clone())?;
        // Only the content counts, so a file that somebody changed gets its right content again.
        if self.there(name)?.is_some_and(|old| old == content) {
            return Ok(());
        }
        let number = self.staged.len();
        self.new
            .write(&number.to_string(), content)
            .with_context(|| format!("cannot write to {}", self.path.display()))?;
        self.staged.insert(name.to_owned(), number);
        Ok(())
    }

    fn list(&mut self, name: &str, bytes: usize, sha256: String) -> Result<()> {
        let bytes = bytes as u64;
        self.left = self.left.checked_sub(bytes).context(
            "the site is larger than the limit. The folder has the old files. Use a larger --max-size",
        )?;
        let file = Listed { name: name.to_owned(), bytes, sha256 };
        ensure!(
            self.files.insert(name.to_owned(), file).is_none(),
            "two files have the name {name}"
        );
        Ok(())
    }

    /// The content that is there now. Fails for a file that another program wrote.
    fn there(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let shown = || format!("cannot read {name} in {}", self.path.display());
        let (folder, last) = split(name);
        let folder = match folder {
            Some(folder) => self.folder(folder, false).with_context(shown)?,
            None => Some(self.root.again()?),
        };
        let Some(folder) = folder else { return Ok(None) };
        let content = folder.read(last, u64::MAX).with_context(shown)?;
        ensure!(
            content.is_none() || self.own.contains(name),
            "{} has a file {name} that is not from this command. Move it, or use another folder",
            self.path.display()
        );
        Ok(content)
    }

    fn folder(&self, path: &str, make: bool) -> Result<Option<Folder>> {
        let mut folder = self.root.again()?;
        for part in path.split('/') {
            match folder.inner(part, make)? {
                Some(next) => folder = next,
                None => return Ok(None),
            }
        }
        Ok(Some(folder))
    }

    /// Moves all new files to their places, writes the list, and removes the old files.
    pub fn finish(self, mut list: Json) -> Result<Done> {
        let result = self.finish_inner(&mut list);
        result.with_context(|| {
            format!("{} can have files of two versions. Run the command again", self.path.display())
        })
    }

    fn finish_inner(&self, list: &mut Json) -> Result<Done> {
        // From here on, a power cut can leave files of both sites, so the second list has both.
        let mut all: BTreeMap<&String, Listed> = BTreeMap::new();
        for name in &self.own {
            let file = Listed { name: name.clone(), bytes: 0, sha256: String::new() };
            all.insert(name, file);
        }
        all.extend(self.files.iter().map(|(name, file)| (name, file.clone())));
        self.replace_list(&self.new, &json!({ "files": all.values().collect::<Vec<_>>() }))?;
        // The pages come after the pictures that they show.
        let (media, pages): (Vec<_>, Vec<_>) =
            self.staged.iter().partition(|(name, _)| in_media(name));
        for (name, number) in media.into_iter().chain(pages) {
            let (folder, last) = split(name);
            let folder = match folder {
                Some(folder) => self.folder(folder, true)?.context("there is no folder")?,
                None => self.root.again()?,
            };
            self.new
                .move_to(&number.to_string(), &folder, last)
                .with_context(|| format!("cannot write {name}"))?;
        }
        list["files"] = json!(self.files.values().collect::<Vec<_>>());
        self.replace_list(&self.root, list)?;
        let mut removed = 0;
        for name in self.own.iter().filter(|name| !self.files.contains_key(*name)) {
            removed += usize::from(self.remove(name)?);
        }
        self.new.remove(LIST)?;
        Ok(Done { written: self.staged.len(), removed })
    }

    fn replace_list(&self, folder: &Folder, list: &Json) -> Result<()> {
        // It has a number, so that the next run removes it when this one stops here.
        let name = self.staged.len().to_string();
        self.new.write(&name, json_for_page(&list.to_string()).as_bytes())?;
        Ok(self.new.move_to(&name, folder, LIST)?)
    }

    /// Removes a file of an earlier run, and the folders that are empty after it.
    fn remove(&self, name: &str) -> Result<bool> {
        let (folder, last) = split(name);
        let Some(mut folder) = folder else { return Ok(self.root.remove(last)?) };
        let Some(open) = self.folder(folder, false)? else { return Ok(false) };
        let is_removed = open.remove(last)?;
        loop {
            let (outer, last) = split(folder);
            let open = match outer {
                Some(outer) => self.folder(outer, false)?,
                None => Some(self.root.again()?),
            };
            let Some(open) = open else { break };
            // Another file can be in it.
            if !open.remove_folder(last)? {
                break;
            }
            let Some(outer) = outer else { break };
            folder = outer;
        }
        Ok(is_removed)
    }
}

impl Drop for Site {
    /// After an error, the new files go away. The second list stays when files moved already.
    fn drop(&mut self) {
        let _ = self.clean();
        let _ = self.root.remove_folder(NEW);
    }
}

/// The folder and the last part of a name.
fn split(name: &str) -> (Option<&str>, &str) {
    name.rsplit_once('/').map_or((None, name), |(folder, last)| (Some(folder), last))
}

fn sha256(content: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, content).as_ref())
}

/// A page can have a name such as `media-kit.html`.
fn in_media(name: &str) -> bool {
    name.strip_prefix(MEDIA).is_some_and(|rest| rest.starts_with('/'))
}

fn is_media(name: &str, sha256: &str) -> bool {
    let rest = name.strip_prefix(MEDIA).and_then(|rest| rest.strip_prefix('/'));
    rest.and_then(|rest| rest.strip_prefix(sha256)).is_some_and(|ending| {
        [".png", ".jpg", ".webp", ".avif", ".woff2", ".bin"].contains(&ending)
    })
}

/// Refuses a name that this command does not make, for example `../a` or `.htaccess`.
fn check_name(name: &str) -> Result<()> {
    let path = name.strip_suffix(".html").or_else(|| name.strip_suffix(".json"));
    let sha256 = name.get(MEDIA.len() + 1..MEDIA.len() + 65).unwrap_or_default();
    let is_hex = sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    let is_good = path.is_some_and(|path| check_path(path).is_ok())
        || (sha256.len() == 64 && is_hex && is_media(name, sha256));
    ensure!(is_good, "'{}' is not a name for a file of the site", honk_core::cut(name));
    Ok(())
}
