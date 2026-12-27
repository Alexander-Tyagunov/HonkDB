//! The password or the key file of an encrypted database.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use honk_core::{Database, Secret, StoreError};

use crate::term;

/// The variable that names a key file, for a container.
const KEY_FILE: &str = "HONK_KEY_FILE";

/// The secret of this run of the program. All commands open their database with it.
static SECRET: OnceLock<Secret> = OnceLock::new();

#[derive(clap::Args)]
pub struct KeyArgs {
    /// The key file of an encrypted database. The variable `HONK_KEY_FILE` can also name it
    #[arg(long, global = true, conflicts_with = "password_file")]
    key_file: Option<PathBuf>,
    /// A file with the password of an encrypted database, or - for the standard input
    #[arg(long, global = true)]
    password_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Write a new key file. Keep a copy: without it, nobody can open the database again
    New { file: PathBuf },
    /// Encrypt a database, or change its password or key file. The encryption is experimental
    ///
    /// The first time, it writes a new file, and the earlier file without encryption stays as
    /// DB.before-upgrade.
    Set {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// The key file for the database from now on
        #[arg(long, required_unless_present = "new_password_file")]
        new_key_file: Option<PathBuf>,
        /// A file with the password for the database from now on, or - for the standard input
        #[arg(long, conflicts_with = "new_key_file")]
        new_password_file: Option<PathBuf>,
        /// Also encrypt all data again with a new data key, for example when somebody knows the
        /// earlier key
        #[arg(long)]
        rewrite: bool,
    },
    /// Write a database again without encryption. The encrypted file stays as DB.before-upgrade
    Remove {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
}

impl KeyArgs {
    /// The same options for another start of this program. The variable goes there by itself.
    #[cfg(unix)]
    pub fn again(&self) -> Result<Vec<&std::ffi::OsStr>> {
        let mut args = Vec::new();
        if let Some(file) = &self.key_file {
            args.extend(["--key-file".as_ref(), file.as_os_str()]);
        }
        if let Some(file) = &self.password_file {
            if file == Path::new("-") {
                bail!("--password-file - works only with one database. Use a file");
            }
            args.extend(["--password-file".as_ref(), file.as_os_str()]);
        }
        Ok(args)
    }

    /// For a database on another computer. The variable is for the files here, so it is no error.
    pub fn refuse(&self) -> Result<()> {
        if self.key_file.is_some() || self.password_file.is_some() {
            bail!(
                "--key-file and --password-file are for a file on this computer. A server \
                 has its database open already"
            );
        }
        Ok(())
    }

    /// Reads the secret before a command starts.
    pub fn load(&self, is_new: bool) -> Result<()> {
        let variable = || std::env::var_os(KEY_FILE).filter(|name| !name.is_empty());
        let secret = match (&self.key_file, &self.password_file) {
            (Some(file), _) => read_key(file)?,
            (None, Some(file)) => read_password(file, is_new)?,
            (None, None) => match variable() {
                Some(file) => read_key(Path::new(&file))?,
                None => return Ok(()),
            },
        };
        // It is empty until here.
        let _ = SECRET.set(secret);
        Ok(())
    }
}

/// The secret for the databases of this run.
pub fn secret() -> Option<&'static Secret> {
    SECRET.get()
}

/// Warns when other users of the computer can read a secret. Some systems for containers give each
/// secret such rights, so it is not an error.
fn warn_of_readers(file: &Path) {
    #[cfg(unix)]
    if let Ok(data) = std::fs::metadata(file)
        && data.is_file()
        && let mode = std::os::unix::fs::PermissionsExt::mode(&data.permissions())
        && mode & 0o077 != 0
        // Another user gave the file to this one through a group, as the service for the key does.
        && !(mode & 0o037 == 0
            && std::os::unix::fs::MetadataExt::uid(&data) != rustix::process::geteuid().as_raw())
    {
        eprintln!("warning: other users can read {0}. Use: chmod 600 {0}", file.display());
    }
    #[cfg(not(unix))]
    let _ = file;
}

fn read_key(file: &Path) -> Result<Secret> {
    warn_of_readers(file);
    Secret::read_key(file).with_context(|| format!("cannot use the key file {}", file.display()))
}

fn read_password(file: &Path, is_new: bool) -> Result<Secret> {
    let mut text = zeroize::Zeroizing::new(String::with_capacity(4096));
    let read = if file == Path::new("-") {
        io::stdin().lock().take(4096).read_to_string(&mut text)
    } else {
        warn_of_readers(file);
        std::fs::File::open(file).and_then(|file| file.take(4096).read_to_string(&mut text))
    };
    read.with_context(|| format!("cannot read the password from {}", file.display()))?;
    let password = text.strip_suffix('\n').unwrap_or(&text);
    let password = password.strip_suffix('\r').unwrap_or(password);
    if password.contains('\n') {
        bail!("{} has more than one line", file.display());
    }
    Ok(if is_new { Secret::new_password(password)? } else { Secret::password(password) })
}

pub fn run(command: Command) -> Result<()> {
    let mut out = term::out();
    match command {
        Command::New { file } => {
            Secret::write_new_key(&file)
                .with_context(|| format!("cannot write {}", file.display()))?;
            let file = file.display();
            writeln!(
                out,
                "wrote {file}. Keep a copy in another safe place, and not beside the database: \
                 without the key, nobody can open the database again"
            )?;
        }
        Command::Set { db, new_key_file, new_password_file, rewrite } => {
            let new = match (new_key_file, new_password_file) {
                (Some(file), _) => read_key(&file)?,
                (None, Some(file)) => read_password(&file, true)?,
                (None, None) => bail!("give --new-key-file or --new-password-file"),
            };
            let shown = db.display();
            match secret() {
                Some(old) if !rewrite => {
                    Database::change_secret(&db, old, &new).with_context(|| {
                        format!(
                            "cannot change {shown}. Keep the old and the new secret until you know \
                             which one opens it"
                        )
                    })?;
                    writeln!(
                        out,
                        "{shown} has the new secret. Copies and backups from before still open \
                         with the old one"
                    )?;
                }
                old => {
                    let done = Database::protect(&db, old, Some(&new));
                    let done = explain(&db, done)?;
                    writeln!(
                        out,
                        "{shown} is encrypted: {} records, checked. The encryption is \
                         experimental, so keep other backups",
                        done.report.records
                    )?;
                    let old = done.old.display();
                    if secret().is_none() {
                        writeln!(
                            out,
                            "WARNING: {old} is the earlier file and is NOT encrypted. Delete it when \
                             the new one works, and also your earlier backups"
                        )?;
                    } else {
                        writeln!(
                            out,
                            "WARNING: {old} is the earlier file and still opens with the OLD secret. \
                             Delete it when the new one works, and also your earlier backups"
                        )?;
                    }
                }
            }
        }
        Command::Remove { db } => {
            let Some(old) = secret() else { bail!("give the --key-file or the --password-file") };
            let done = explain(&db, Database::protect(&db, Some(old), None))?;
            writeln!(
                out,
                "{} is not encrypted any more: {} records, checked",
                db.display(),
                done.report.records
            )?;
            let old = done.old.display();
            writeln!(out, "{old} is the earlier file. Delete it when you do not need it")?;
        }
    }
    Ok(())
}

/// Adds what the person can do to an error about the encryption.
pub fn explain<T>(path: &Path, result: honk_core::Result<T>) -> Result<T> {
    use honk_core::Error::Store;
    let help = match &result {
        Err(Store(StoreError::Encrypted)) => " Use --key-file FILE or --password-file FILE",
        _ => "",
    };
    result
        .map_err(|error| {
            let error = anyhow::Error::from(error);
            if help.is_empty() { error } else { error.context(help.trim().to_owned()) }
        })
        .with_context(|| format!("cannot open {}", path.display()))
}
