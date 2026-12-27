//! The file `DB.views` with the published views.
//!
//! It is beside the database and not in it. Thus a backup has no views, and a restore cannot publish
//! an old one again.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::{fs, mem};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::files::{self, Stamp};
use crate::{Id, MAX_VIEWS, View};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ViewFile {
    views: Vec<View>,
}

/// The views of one database. It reads the file again after a change, also of another program.
pub struct Views {
    path: PathBuf,
    loaded: Mutex<(Option<Stamp>, Vec<View>)>,
}

impl Views {
    /// The views beside the database `db`.
    pub fn of(db: &Path) -> Self {
        Self { path: files::with_suffix(db, ".views"), loaded: Mutex::default() }
    }

    /// All views, in the order of their publishing.
    pub fn all(&self) -> Result<Vec<View>> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = fs::metadata(&self.path).and_then(|file| files::stamp(&file)).ok();
        if stamp.is_none() || stamp != loaded.0 {
            *loaded = Default::default();
            *loaded = (stamp, files::read::<ViewFile>(&self.path)?.views);
        }
        Ok(loaded.1.clone())
    }

    /// Adds a view, or takes the place of the one with the same name.
    pub(crate) fn put(&self, view: View, is_new: bool) -> Result<()> {
        self.change(|views| {
            if let Some(old) = views.iter_mut().find(|old| old.id == view.id) {
                *old = view;
                return Ok(());
            }
            ensure!(is_new, "this live view is gone");
            ensure!(
                views.len() < MAX_VIEWS,
                "a database can have {MAX_VIEWS} live views. Remove one first"
            );
            views.push(view);
            Ok(())
        })
    }

    /// Stops a view. Its settings stay in the list.
    pub fn stop(&self, id: &Id, why: &str) -> Result<()> {
        self.change(|views| {
            let view = views.iter_mut().find(|view| view.id == *id);
            let view = view.context("this live view is gone")?;
            view.stopped.get_or_insert_with(|| why.to_owned());
            Ok(())
        })
    }

    /// Stops a view and forgets it.
    pub fn remove(&self, id: &Id) -> Result<()> {
        self.change(|views| {
            let before = views.len();
            views.retain(|view| view.id != *id);
            ensure!(views.len() < before, "this live view is gone");
            Ok(())
        })
    }

    /// Runs `work` while nobody can change the views, or returns `false` when this one changed already.
    pub(crate) fn while_same(
        &self,
        view: &View,
        work: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let _lock = files::lock(&self.path)?;
        let is_same = self.all()?.contains(view);
        if is_same {
            work()?;
        }
        Ok(is_same)
    }

    fn change(&self, change: impl FnOnce(&mut Vec<View>) -> Result<()>) -> Result<()> {
        files::replace(&self.path, |file: &mut ViewFile| {
            let mut views = mem::take(&mut file.views);
            change(&mut views)?;
            file.views = views;
            Ok(())
        })
    }
}
