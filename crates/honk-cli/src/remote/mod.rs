//! An address in the place of a database file: a database that `honk serve` has open, on this computer
//! or on another one.
//!
//! 1. [`address`] reads the address, and [`host`] the one of `ssh://HOST`. Its parts become arguments of a
//!    program.
//! 2. For another computer, [`tunnel`] starts `ssh`, which connects a private socket here with the port of
//!    the server there. On Windows, each connection has a `ssh` of its own, see `pipe.rs`.
//! 3. [`client`] asks for a token and sends the requests of a command. The token decides what a person
//!    can read, as for each client of the server.
//! 4. [`link`] does the same for the desktop app, which has no code for a network.
//!
//! The commands that change data use a [`crate::target::Target`], which sends the same changes to a file
//! here or to the server.

pub mod access;
pub mod address;
pub mod asks;
pub mod client;
pub mod commands;
pub mod host;
pub mod import;
mod lines;
pub mod link;
pub mod options;
#[cfg(any(windows, test))]
pub mod pipe;
pub mod reach;
#[cfg(any(windows, test))]
pub mod rights;
pub mod saved;
#[cfg(unix)]
pub mod tunnel;
#[cfg(windows)]
#[path = "tunnel_windows.rs"]
pub mod tunnel;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use anyhow::{Result, bail};
use clap::builder::{PathBufValueParser, TypedValueParser};

use address::{Address, NO_PROOF, is_remote};
use honk_import::{FileKind, Step};

use crate::history::Request;

pub const PORT: u16 = 7600;

#[derive(Default, clap::Args)]
pub struct RemoteArgs {
    /// Only for a server, such as <ssh://HOST>: a private file with its token. Without it, the command
    /// uses the key ring of `honk login`, or asks for a token
    #[arg(long, value_name = "FILE", conflicts_with = "login")]
    token_file: Option<PathBuf>,
    /// Only for a server, such as <ssh://HOST>: the user in the key ring, when it has more than one
    #[arg(long, value_name = "NAME")]
    login: Option<String>,
    /// Only for a server, such as <https://127.0.0.1>: its certificate as a PEM file, when it uses TLS
    #[arg(long, value_name = "FILE")]
    server_cert: Option<PathBuf>,
    /// Only for <ssh://HOST>: the port of the server on that computer, which is 7600 without this
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    server_port: Option<u16>,
}

/// Where a server is, and how to know it.
pub struct Place {
    pub address: Address,
    /// The port of the server on its computer. A socket has none.
    pub port: u16,
    pub token_file: Option<PathBuf>,
    pub server_cert: Option<PathBuf>,
    /// The user in the key ring.
    pub login: Option<String>,
    /// The command makes a change that needs a signature.
    pub signs: bool,
}

impl Place {
    /// How the key ring calls this server. Each address of one server is another entry.
    pub fn id(&self) -> Result<String> {
        Ok(match &self.address {
            Address::Ssh(_) => format!("{} port {}", self.address, self.port),
            Address::Socket(folder) => Address::Socket(std::path::absolute(folder)?).to_string(),
            Address::Here(_) | Address::Saved(_) => self.address.to_string(),
        })
    }

    pub fn from_id(id: &str) -> Result<Self> {
        let wrong = || format!("the key ring has a wrong address: {id}");
        let (address, port) = id.split_once(" port ").map_or((id, None), |(a, b)| (a, Some(b)));
        let server_port = port.map(str::parse).transpose().with_context(wrong)?;
        Self::of(Path::new(address), server_port)?.with_context(wrong)
    }

    /// The place of a server, before it is known how to prove it.
    pub fn of(address: &Path, server_port: Option<u16>) -> Result<Option<Self>> {
        RemoteArgs { server_port, ..RemoteArgs::default() }.place(address)
    }
}

impl RemoteArgs {
    /// The options for a server of the list of the desktop app.
    pub fn of(login: Option<String>, server_cert: Option<PathBuf>, port: Option<u16>) -> Self {
        Self { token_file: None, login, server_cert, server_port: port }
    }

    pub fn has_token(&self) -> bool {
        self.token_file.is_some()
    }

    /// The same options for another start of this program.
    pub fn again(&self) -> Vec<std::ffi::OsString> {
        let mut args = Vec::new();
        for (name, file) in
            [("--token-file", &self.token_file), ("--server-cert", &self.server_cert)]
        {
            if let Some(file) = file {
                args.extend([name.into(), file.clone().into_os_string()]);
            }
        }
        if let Some(login) = &self.login {
            args.push(format!("--login={login}").into());
        }
        if let Some(port) = self.server_port {
            args.extend(["--server-port".into(), port.to_string().into()]);
        }
        args
    }

    /// `None` is a file on this computer.
    pub fn place(&self, db: &Path) -> Result<Option<Place>> {
        let Some((address, login)) = Address::read(db)? else {
            let files = [&self.token_file, &self.server_cert];
            let has_file = files.iter().any(|file| file.is_some());
            if has_file || self.server_port.is_some() || self.login.is_some() {
                bail!(
                    "--token-file, --login, --server-cert and --server-port are only for a server, such \
                     as ssh://HOST"
                );
            }
            return Ok(None);
        };
        if login.is_some() && (self.login.is_some() || self.token_file.is_some()) {
            bail!("the address has the user already, so leave out --login and --token-file");
        }
        if let Address::Saved(name) = &address {
            if !self.again().is_empty() {
                bail!("a saved connection has its own token, user, certificate and port");
            }
            return saved::place(name).map(Some);
        }
        let port = match &address {
            Address::Ssh(_) => self.server_port.unwrap_or(PORT),
            _ if self.server_port.is_some() => {
                bail!("--server-port is only for ssh://HOST. Write the port in the address");
            }
            Address::Socket(_) if self.server_cert.is_some() => {
                bail!("a socket has no certificate: the system proves the user of the server");
            }
            Address::Socket(_) => PORT,
            Address::Here(here) if !here.has_tls && self.server_cert.is_some() => {
                bail!("http:// has no --server-cert. Use https:// for a server with TLS");
            }
            Address::Here(here) if !here.has_tls && self.login.is_some() => bail!(NO_PROOF),
            Address::Here(here) => here.port,
            Address::Saved(_) => unreachable!("it has its own port"),
        };
        Ok(Some(Place {
            address,
            port,
            token_file: self.token_file.clone(),
            server_cert: self.server_cert.clone(),
            login: login.or_else(|| self.login.clone()),
            signs: false,
        }))
    }

    /// The same for a command that can change roles, triggers, scheduled actions or users.
    pub fn place_to_sign(&self, db: &Path, signs: bool) -> Result<Option<Place>> {
        Ok(self.place(db)?.map(|place| Place { signs, ..place }))
    }
}

impl Place {
    /// For the programs that need the connection of `ssh`.
    pub fn needs_ssh(&self) -> Result<()> {
        if !matches!(self.address, Address::Ssh(_) | Address::Saved(_)) {
            bail!(
                "this needs the file, ssh://HOST, or a server that this computer joined with honk login \
                 add. For other people, `honk web` gives a web page"
            );
        }
        Ok(())
    }
}

/// What a command wants from the server.
pub enum Task<'t> {
    Describe,
    History(Request),
    /// The body of a `/v1/write`, as a person wrote it.
    Write {
        body: &'t [u8],
    },
    Query {
        query: &'t str,
        max_rows: usize,
        zone: Option<&'t str>,
        params: Option<&'t str>,
    },
    Export(Export<'t>),
}

pub struct Export<'t> {
    pub query: &'t str,
    pub kind: FileKind,
    pub steps: &'t [Step],
    /// Without it, the rows go to the standard output.
    pub output: Option<&'t Path>,
    /// Makes this file, after the server accepted the query.
    pub create: fn(&Path) -> Result<File>,
}

pub fn run(place: Place, task: Task<'_>) -> Result<ExitCode> {
    commands::run(place, task)
}

/// For the commands that need the file of the database.
pub fn refuse(db: &Path) -> Result<()> {
    if is_remote(db) {
        bail!(
            "this command needs the file of the database. Run it on the computer that has the file. \
             An address works with the commands that show a --server-port in their --help"
        );
    }
    Ok(())
}

/// The same for the argument of a command that does not open the database in the usual way.
pub fn local() -> impl TypedValueParser<Value = PathBuf> {
    PathBufValueParser::new().try_map(|db| refuse(&db).map(|()| db))
}
