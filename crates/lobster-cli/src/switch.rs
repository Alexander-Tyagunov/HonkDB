//! `.open` and `.new` of the shell: another database in the place of this one.
//!
//! The shell closes its database and starts `lobster shell` again in its own place. So nothing of the first
//! connection goes to the second one: no token, no key and no signal handler. The new start reads its
//! keys and asks for its token as each other command.

use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail, ensure};

use crate::remote::address::Address;

/// What the person wrote after `.open` or `.new`.
pub struct Next {
    db: PathBuf,
    options: Vec<OsString>,
}

impl Next {
    /// The path can have spaces. The options start at the first ` --`.
    fn read(text: &str, example: &str) -> Result<Self> {
        // The program reads its input in large parts, and these would be lost.
        ensure!(
            io::stdin().is_terminal(),
            "this works only at a terminal. In a script, start lobster shell for each database"
        );
        let (db, options) = text.split_once(" --").unwrap_or((text, ""));
        ensure!(!db.trim().is_empty(), "write the database, as in {example}");
        let options = options.split_whitespace().enumerate();
        let options =
            options.map(|(i, word)| if i == 0 { format!("--{word}") } else { word.into() });
        Ok(Self { db: home(db.trim()).into(), options: options.map(|word| home(&word)).collect() })
    }

    /// Looks for the usual mistakes while the first database is still open.
    pub fn open(text: &str) -> Result<Self> {
        let next = Self::read(text, ".open shop.lobster or .open ssh://HOST")?;
        if Address::read(&next.db)?.is_none() && !next.db.is_file() {
            bail!("there is no file {}. To make one, use .new", next.db.display());
        }
        Ok(next)
    }

    /// Makes the file.
    pub fn new(text: &str) -> Result<Self> {
        let next = Self::read(text, ".new shop.lobster")?;
        // It prints the reason of an error.
        ensure!(next.command("new")?.status()?.success(), "there is no new database");
        Ok(next)
    }

    fn command(&self, name: &str) -> Result<Command> {
        let mut command = Command::new(env::current_exe().context("cannot find this program")?);
        command.arg(name).args(&self.options).arg("--").arg(&self.db);
        Ok(command)
    }

    /// Starts the shell again. The first database must be closed.
    pub fn start(&self) -> Result<ExitCode> {
        let mut command = self.command("shell")?;
        #[cfg(unix)]
        {
            let error = std::os::unix::process::CommandExt::exec(&mut command);
            Err(error).context("cannot start the shell again")
        }
        #[cfg(not(unix))]
        {
            let is_good = command.status().context("cannot start the shell again")?.success();
            Ok(if is_good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
    }
}

/// The shell of the system is not there to do this.
fn home(text: &str) -> OsString {
    let (start, path) = text.split_at(if text.starts_with("unix:") { "unix:".len() } else { 0 });
    match (path.strip_prefix("~/"), env::home_dir()) {
        (Some(path), Some(home)) => {
            let mut all = OsString::from(start);
            all.push(home.join(path));
            all
        }
        _ => text.into(),
    }
}
