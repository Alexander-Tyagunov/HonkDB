//! Replaces a database by a new file with the same content, and keeps the earlier file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

use lobster_store::{Error as StoreError, sync_parent};

use crate::database::{DEFAULT_CACHE, Protect};
use crate::{CheckReport, Database, Result, Secret};

/// What [`Database::upgrade`] did.
#[derive(Clone, Debug)]
pub struct Upgrade {
    /// The check of the new file.
    pub report: CheckReport,
    /// The earlier database. It did not change.
    pub old: PathBuf,
    /// The size of the earlier database.
    pub old_bytes: u64,
    /// The size of the new one.
    pub new_bytes: u64,
}

impl Database {
    /// Writes the database at `path` again, with the newest format and without free pages. The
    /// earlier file becomes `path` with `.before-upgrade`. It is an error if that name is in use.
    ///
    /// No other program can use the database until this returns. When it returns an error, or stops
    /// at any moment, the database at `path` is the earlier one or the complete new one.
    pub fn upgrade(path: impl AsRef<Path>) -> Result<Upgrade> {
        Self::upgrade_as(path, None)
    }

    /// The same for an encrypted database. The new file has the same data key.
    pub fn upgrade_as(path: impl AsRef<Path>, secret: Option<&Secret>) -> Result<Upgrade> {
        Self::rewrite(path.as_ref(), secret, Protect::Same)
    }

    /// Writes the database again as [`Self::upgrade`] does, but with a new data key and the secret
    /// `new`. Without `new`, the new file is not encrypted. The earlier file keeps its protection:
    /// when it had none, delete it.
    pub fn protect(
        path: impl AsRef<Path>,
        old: Option<&Secret>,
        new: Option<&Secret>,
    ) -> Result<Upgrade> {
        Self::rewrite(path.as_ref(), old, Protect::New(new))
    }

    fn rewrite(path: &Path, secret: Option<&Secret>, protect: Protect<'_>) -> Result<Upgrade> {
        // A rename of a symbolic link would leave the file at its place.
        let path = fs::canonicalize(path).map_err(StoreError::from)?;
        let old = with_suffix(&path, ".before-upgrade");
        let new = with_suffix(&path, ".upgrade");
        let db = Self::open_as(&path, secret, DEFAULT_CACHE)?;
        if old.try_exists().map_err(StoreError::from)? {
            let exists = io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists already. Move it away first", old.display()),
            );
            return Err(StoreError::from(exists).into());
        }
        // A computer that lost its power leaves a part of a copy, which no one can need.
        let _ = fs::remove_file(with_suffix(&new, ".partial"));
        let _ = fs::remove_file(&new);
        let report = db.rebuild(&new, protect)?;
        let snapshot = db.read()?;
        let mut records = 0;
        for collection in &snapshot.catalog().collections {
            records += snapshot.count(collection)?;
        }
        if records != report.records {
            let _ = fs::remove_file(&new);
            let what = format!("the copy has {} records, not {records}", report.records);
            return Err(StoreError::Corrupt(what).into());
        }
        let new_bytes = fs::metadata(&new).map_err(StoreError::from)?.len();
        let permissions = fs::metadata(&path).map_err(StoreError::from)?.permissions();
        // Others could read an encrypted file without harm, and must not read the plain one.
        let is_private = secret.is_some() && matches!(protect, Protect::New(None));
        let permissions = if is_private { only_owner(&permissions) } else { permissions };
        replace(&new, &path, &old, permissions).map_err(StoreError::from)?;
        Ok(Upgrade { report, old, old_bytes: db.usage().bytes, new_bytes })
    }
}

/// Puts the file `new` at `path`, and gives the file that was there the name `old`.
///
/// Where the file system permits it, `path` always is one of the two complete files.
pub fn replace_file(new: &Path, path: &Path, old: &Path) -> io::Result<()> {
    // The same persons as before can use the database.
    replace(new, path, old, fs::metadata(path)?.permissions())
}

fn replace(new: &Path, path: &Path, old: &Path, permissions: fs::Permissions) -> io::Result<()> {
    fs::set_permissions(new, permissions)?;
    // Windows cannot replace a file that is open.
    if cfg!(unix) && fs::hard_link(path, old).is_ok() {
        if let Err(error) = fs::rename(new, path) {
            // This is only the second name of the file at `path`.
            fs::remove_file(old)?;
            return Err(error);
        }
    } else {
        fs::rename(path, old)?;
        if let Err(error) = fs::rename(new, path) {
            fs::rename(old, path)?;
            return Err(error);
        }
    }
    sync_parent(path)
}

/// Windows has no such numbers. There, a new file has the rights of its folder.
fn only_owner(permissions: &fs::Permissions) -> fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::Permissions::from_mode(permissions.mode() & 0o700)
    }
    #[cfg(not(unix))]
    permissions.clone()
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}
