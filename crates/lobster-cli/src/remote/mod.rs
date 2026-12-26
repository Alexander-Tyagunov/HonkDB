//! `ssh://HOST` in the place of a database file: a database that `lobster serve` has open on another
//! computer.
//!
//! 1. [`host`] reads the address. Its parts become arguments of a program.
//! 2. [`tunnel`] starts `ssh`, which connects a private socket here with the port of the server there.
//! 3. [`client`] asks for a token and sends the requests of a command. The token decides what a person
//!    can read, as for each client of the server.
//! 4. [`link`] does the same for the desktop app, which has no code for a network.
//!
//! The commands that change data use a [`crate::target::Target`], which sends the same changes to a file
//! here or to the server.

#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod commands;
pub mod host;
#[cfg(unix)]
pub mod import;
#[cfg(unix)]
mod lines;
#[cfg(unix)]
pub mod link;
#[cfg(unix)]
pub mod tunnel;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::builder::{PathBufValueParser, TypedValueParser};

use host::{Host, is_remote};
use lobster_import::{FileKind, Step};

use crate::history::Request;

const PORT: u16 = 7600;

#[derive(clap::Args)]
pub struct RemoteArgs {
    /// Only for <ssh://HOST>: a private file with the token for the server. Without it, the command asks
    #[arg(long, value_name = "FILE")]
    token_file: Option<PathBuf>,
    /// Only for <ssh://HOST>: the certificate of the server as a PEM file, when it uses TLS
    #[arg(long, value_name = "FILE")]
    server_cert: Option<PathBuf>,
    /// Only for <ssh://HOST>: the port of the server on that computer, which is 7600 without this
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    server_port: Option<u16>,
}

/// Where a server on another computer is, and how to know it.
#[cfg_attr(not(unix), allow(dead_code, reason = "ssh:// does not work there"))]
pub struct Place {
    pub host: Host,
    pub port: u16,
    pub token_file: Option<PathBuf>,
    pub server_cert: Option<PathBuf>,
}

impl RemoteArgs {
    /// `None` is a file on this computer.
    pub fn place(&self, db: &Path) -> Result<Option<Place>> {
        let Some(host) = Host::read(db)? else {
            if self.token_file.is_some() || self.server_cert.is_some() || self.server_port.is_some()
            {
                bail!("--token-file, --server-cert and --server-port are only for ssh://HOST");
            }
            return Ok(None);
        };
        Ok(Some(Place {
            host,
            port: self.server_port.unwrap_or(PORT),
            token_file: self.token_file.clone(),
            server_cert: self.server_cert.clone(),
        }))
    }
}

/// What a command wants from the other computer.
#[cfg_attr(not(unix), allow(dead_code, reason = "ssh:// does not work there"))]
pub enum Task<'t> {
    Describe,
    History(Request),
    /// The body of a `/v1/write`, as a person wrote it.
    Write {
        body: &'t [u8],
    },
    Shell,
    Query {
        query: &'t str,
        max_rows: usize,
        zone: Option<&'t str>,
        params: Option<&'t str>,
    },
    Export(Export<'t>),
}

#[cfg_attr(not(unix), allow(dead_code, reason = "ssh:// does not work there"))]
pub struct Export<'t> {
    pub query: &'t str,
    pub kind: FileKind,
    pub steps: &'t [Step],
    /// Without it, the rows go to the standard output.
    pub output: Option<&'t Path>,
    /// Makes this file, after the server accepted the query.
    pub create: fn(&Path) -> Result<File>,
}

#[cfg(unix)]
pub fn run(place: Place, task: Task<'_>) -> Result<ExitCode> {
    commands::run(place, task)
}

#[cfg(not(unix))]
pub fn run(_: Place, _: Task<'_>) -> Result<ExitCode> {
    bail!("ssh:// works only on macOS and Linux");
}

/// For the commands that need the file of the database.
pub fn refuse(db: &Path) -> Result<()> {
    if is_remote(db) {
        bail!(
            "this command needs the file of the database. Run it on the computer that has the file. \
             ssh:// works with the commands that show a --server-port in their --help"
        );
    }
    Ok(())
}

/// The same for the argument of a command that does not open the database in the usual way.
pub fn local() -> impl TypedValueParser<Value = PathBuf> {
    PathBufValueParser::new().try_map(|db| refuse(&db).map(|()| db))
}
