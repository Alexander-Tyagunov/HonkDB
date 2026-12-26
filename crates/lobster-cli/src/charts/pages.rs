//! The folder with the finished pages, `ID.html`. Another program copies them to their readers.

use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, ensure};
use lobster_core::sync_parent;

use super::definition::{Chart, Charts};
use crate::frames::store::{Id, remove_if_there};
use crate::log;
use crate::web::identity::check_owner;

const PAGE: &str = ".html";
/// A page before it takes the place of the old one.
const NEW: &str = ".html.new";

pub fn file_name(id: &Id) -> String {
    format!("{id}{PAGE}")
}

pub struct Pages {
    folder: PathBuf,
    charts: Charts,
    /// The look at the definition and the change of a page are one step. So a page never comes back
    /// after its chart is gone.
    turn: Mutex<()>,
}

impl Pages {
    pub fn open(folder: &Path, charts: Charts) -> Result<Self> {
        let folder = fs::canonicalize(folder)
            .with_context(|| format!("cannot open the folder {}", folder.display()))?;
        let private = fs::canonicalize(charts.path())?;
        ensure!(
            !folder.starts_with(&private) && !private.starts_with(&folder),
            "the folder for the pages and the folder with the tokens must not be in each other"
        );
        let pages = Self { folder, charts, turn: Mutex::new(()) };
        pages.check()?;
        Ok(pages)
    }

    /// Keeps other writers away, because each one deletes the pages of charts that it does not know.
    /// The system gives the lock back when the program ends.
    pub fn lock(&self) -> Result<File> {
        let folder = File::open(&self.folder)?;
        folder.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => {
                anyhow!("another program writes pages to {}", self.folder.display())
            }
            TryLockError::Error(error) => error.into(),
        })?;
        Ok(folder)
    }

    /// Other users can read the pages, and only this user can change them.
    fn check(&self) -> Result<()> {
        let data = fs::symlink_metadata(&self.folder)?;
        check_owner(&self.folder, &data, &[rustix::process::geteuid().as_raw()], 0o022)
    }

    /// Replaces a page in one step, when `chart` is still what the owner wants. `None` stands for a
    /// definition that nobody can read. Returns `false` when there is another one now.
    pub fn write(&self, id: &Id, chart: Option<&Chart>, page: &str) -> Result<bool> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let is_same = match self.charts.find(id) {
            Ok(None) => false,
            Ok(Some(now)) => chart == Some(&now),
            Err(_) => chart.is_none(),
        };
        if !is_same {
            return Ok(false);
        }
        self.check()?;
        let (path, new) = (self.folder.join(file_name(id)), self.folder.join(format!("{id}{NEW}")));
        remove_if_there(&new)?;
        let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new);
        let mut file = file.with_context(|| format!("cannot make {}", new.display()))?;
        // Also when the program has a strict umask: the program that copies has another user.
        file.set_permissions(Permissions::from_mode(0o644))?;
        file.write_all(page.as_bytes())?;
        file.sync_all()?;
        fs::rename(&new, &path)?;
        sync_parent(&path)?;
        Ok(true)
    }

    /// Writes a page without numbers. When that fails, for example on a full disk, there is no page.
    pub fn empty(&self, id: &Id, chart: Option<&Chart>, page: &str) -> Result<bool> {
        self.write(id, chart, page).or_else(|error| {
            remove_if_there(&self.folder.join(file_name(id)))?;
            Err(error)
        })
    }

    /// Deletes the page of each chart that is gone. Other files in the folder stay. One file that
    /// cannot go does not stop the work for the others.
    pub fn sweep(&self) -> Result<Vec<Id>> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let all = self.charts.all()?;
        self.check()?;
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let page = name.strip_suffix(PAGE).and_then(Id::read);
            let is_new = name.strip_suffix(NEW).and_then(Id::read).is_some();
            if (is_new || page.is_some_and(|id| !all.contains(&id)))
                && let Err(error) = remove_if_there(&entry.path())
            {
                log::error(&format!("{error:#}"));
            }
        }
        Ok(all)
    }
}
