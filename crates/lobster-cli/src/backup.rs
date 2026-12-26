//! `lobster backup`, `lobster restore` and `lobster upgrade`.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use lobster_core::{DEFAULT_CACHE, Database, StoreError, replace_file};

use crate::key;
use crate::term;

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
    term::line(format_args!(
        "{}: {} records, checked, in {:.2} s",
        shown.display(),
        report.records,
        start.elapsed().as_secs_f64()
    ))?;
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
    let _lock = match Database::open_as(db, key::secret(), DEFAULT_CACHE) {
        Err(lobster_core::Error::Store(StoreError::Locked)) => {
            bail!("another program uses {}. Stop it first", db.display())
        }
        other => other.ok(),
    };
    let new = with_suffix(db, ".restore");
    copy(backup, &new, db)?;
    replace_file(&new, db, &old)?;
    term::line(format_args!("the earlier database is now {}", old.display()))?;
    Ok(())
}

pub fn upgrade(db: &Path) -> Result<()> {
    let start = Instant::now();
    let done = Database::upgrade_as(db, key::secret())
        .with_context(|| format!("cannot upgrade {}", db.display()))?;
    let mb = |bytes: u64| bytes as f64 / 1e6;
    writeln!(
        term::out(),
        "{}: {} records, checked, {:.1} MB before and {:.1} MB now, in {:.2} s\n\
         the earlier database is {}. Delete it when you do not need it",
        db.display(),
        done.report.records,
        mb(done.old_bytes),
        mb(done.new_bytes),
        start.elapsed().as_secs_f64(),
        done.old.display()
    )?;
    Ok(())
}

pub fn repair(db: &Path, remove: bool) -> Result<()> {
    let (refused, copy) = Database::repair(db, key::secret(), remove)
        .with_context(|| format!("cannot repair {}", db.display()))?;
    for one in &refused {
        term::line(format_args!("{one}"))?;
        term::line(format_args!("  refused: {}", one.reason))?;
        if let Some(why) = &one.lost_name {
            term::line(format_args!(
                "  its name does not go into the list of old names: {why}. Do not give the name to \
                 another field"
            ))?;
        }
    }
    match copy {
        _ if refused.is_empty() => term::line(format_args!("there is nothing to repair")),
        None => {
            term::line(format_args!("to remove them: lobster repair --remove {}", db.display()))
        }
        Some(copy) => term::line(format_args!(
            "removed. No record changed. The earlier database is {}\n\
             Write the removed rules again in a form that this version accepts. Until then, no write \
             is tested by a removed check, and a token with a removed role does not work",
            copy.display()
        )),
    }?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}
