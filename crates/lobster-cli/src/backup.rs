//! `lobster backup` and `lobster restore`.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use lobster_core::{Database, StoreError};

pub fn backup(db: &Database, to: &Path) -> Result<()> {
    copy(db, to, to)
}

/// Copies `db` to `to`. The message names the file `shown`.
fn copy(db: &Database, to: &Path, shown: &Path) -> Result<()> {
    if to.try_exists()? {
        bail!("{} exists already", to.display());
    }
    let start = Instant::now();
    let report = db.backup(to).with_context(|| format!("cannot write {}", to.display()))?;
    writeln!(
        io::stdout(),
        "{}: {} records, checked, in {:.2} s",
        shown.display(),
        report.records,
        start.elapsed().as_secs_f64()
    )?;
    Ok(())
}

/// The backup is checked before anything happens to the current database.
pub fn restore(backup: &Database, db: &Path, replace: bool) -> Result<()> {
    if !db.try_exists()? {
        return copy(backup, db, db);
    }
    if !replace {
        bail!("{} exists already. Use --replace to replace it", db.display());
    }
    let old = with_suffix(db, ".before-restore");
    if old.try_exists()? {
        bail!("{} exists already. Move it away first", old.display());
    }
    // The lock stops other programs until the end. A damaged file has no lock, but it opens for
    // nobody.
    let _lock = match Database::open(db) {
        Err(lobster_core::Error::Store(StoreError::Locked)) => {
            bail!("another program uses {}. Stop it first", db.display())
        }
        other => other.ok(),
    };
    let new = with_suffix(db, ".restore");
    copy(backup, &new, db)?;
    fs::rename(db, &old)?;
    if let Err(error) = fs::rename(&new, db) {
        fs::rename(&old, db)?;
        return Err(error.into());
    }
    writeln!(io::stdout(), "the earlier database is now {}", old.display())?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}
