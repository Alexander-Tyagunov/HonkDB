//! `honk login`: the databases on other computers that this person can use from here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use zeroize::Zeroizing;

use super::file::{self, Of, Ring};
use super::join::{self, select};
use crate::remote::Place;
use crate::remote::address::Address;
use crate::remote::client::{Access, Client, connect, open_ring};
use crate::remote::tunnel::Questions;
use crate::term;
use crate::token::hex;
use crate::web::{identity, prompt};

const NEEDS_TERMINAL: &str = "A person must run this command";

#[derive(Subcommand)]
pub enum Command {
    /// Join a database with a one-time password from an admin
    ///
    /// This computer makes its own keys, and saves them in your key ring. One password opens the key ring
    /// with the keys for all your databases. It never leaves this computer. The first time, the command
    /// asks you to make it.
    Add {
        #[command(flatten)]
        server: ServerArgs,
        /// The certificate of the server as a PEM file. Only <unix:DIR> needs none. SSH proves the computer
        /// and not the program there, so the one-time password goes only to the server with this certificate
        #[arg(long, value_name = "FILE")]
        server_cert: Option<PathBuf>,
        /// Your name at this database. Only its first admin can select one here
        #[arg(long)]
        name: Option<String>,
        /// How the list of the users calls this computer. Without it: the name in the system
        #[arg(long)]
        computer: Option<String>,
    },
    /// Show the databases in your key ring
    List,
    /// Remove the keys for a database from this computer
    Remove {
        #[command(flatten)]
        server: ServerArgs,
        /// The user, when the key ring has more than one for this server
        #[arg(long, value_name = "NAME")]
        login: Option<String>,
    },
    /// Use another certificate for a database, after its server got a new one
    Certificate {
        #[command(flatten)]
        server: ServerArgs,
        /// The new certificate as a PEM file
        #[arg(long, value_name = "FILE")]
        server_cert: PathBuf,
        /// The user, when the key ring has more than one for this server
        #[arg(long, value_name = "NAME")]
        login: Option<String>,
    },
    /// Make new keys for all databases. The old ones stop, also in a copy of the key ring
    Renew,
    /// Change the password of the key ring, and make new keys for all databases
    Password,
}

#[derive(clap::Args)]
pub struct ServerArgs {
    /// The address, such as <ssh://HOST>, <https://127.0.0.1:7600> or <unix:DIR>
    server: PathBuf,
    /// Only for <ssh://HOST>: the port of the server on that computer, which is 7600 without this
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    server_port: Option<u16>,
}

impl ServerArgs {
    fn place(&self) -> Result<Place> {
        let place = Place::of(&self.server, self.server_port)?;
        let place = place.context("give the address of a server, such as ssh://HOST")?;
        ensure!(
            place.login.is_none(),
            "write the address without a user. honk login --help shows the option for the name"
        );
        Ok(place)
    }
}

pub fn run(command: Command) -> Result<()> {
    let path = file::place()?;
    match command {
        Command::Add { server, server_cert, name, computer } => {
            add(&path, server.place()?, server_cert.as_deref(), name.as_deref(), computer)
        }
        Command::List => list(&path),
        Command::Remove { server, login } => remove(&path, &server.place()?, login.as_deref()),
        Command::Certificate { server, server_cert, login } => {
            set_certificate(&path, &server.place()?, &server_cert, login.as_deref())
        }
        Command::Renew => renew(&path, None),
        Command::Password => set_password(&path),
    }
}

fn add(
    path: &Path,
    place: Place,
    server_cert: Option<&Path>,
    name: Option<&str>,
    computer: Option<String>,
) -> Result<()> {
    let certificate = server_cert.map(identity::certificate).transpose()?;
    match (&place.address, &certificate) {
        (Address::Socket(_), Some(_)) => {
            bail!("a socket has no certificate: the system proves the user of the server")
        }
        (Address::Here(here), _) if !here.has_tls => bail!(
            "nobody can join over http://, because nothing proves the server. Start honk serve with \
             --tls-cert or --socket, and use https:// or unix:DIR"
        ),
        (Address::Ssh(_) | Address::Here(_), None) => bail!(
            "to join needs --server-cert FILE, the certificate of the server from its --tls-cert. The \
             one-time password goes only to the server that has it"
        ),
        _ => {}
    }
    let computer = computer.map_or_else(this_computer, Ok)?;
    let address = place.id()?;
    let old = file::load(path)?;
    let link = connect(&place, certificate.clone(), Questions::Terminal)?;
    let (ring, opener) = match &old {
        Some(ring) => (ring.clone(), open_ring(path, true, NEEDS_TERMINAL)?),
        None => {
            eprintln!(
                "This computer has no key ring yet. Make a password for it. It opens the keys for all \
                 your databases on this computer, and nobody can give it back to you."
            );
            Ring::new(&prompt::new_password()?)?
        }
    };
    let password = prompt::secret("One-time password from an admin", NEEDS_TERMINAL)?;
    let certificate = certificate.map(|certificate| hex(&certificate));
    let of = Of { address: address.clone(), name: None, computer: computer.clone(), certificate };
    let keys = join::prepare(path, old.as_ref(), &ring, &opener, of)?;
    let mut client = Client::new(Access::with_keys(link, place, &keys)?)?;
    let user = (password.as_str(), name, computer.as_str());
    let name = join::join(&mut client, (path, &opener), (&address, &keys), user)?;
    term::line(format_args!("{address}: this computer can work as {name} now"))?;
    Ok(())
}

/// The name of this computer in the system, with only the characters that the server permits.
fn this_computer() -> Result<String> {
    #[cfg(unix)]
    let name = rustix::system::uname().nodename().to_string_lossy().into_owned();
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let is_plain = |c: &char| c.is_ascii_alphanumeric() || "-_.".contains(*c);
    let name: String = name.chars().filter(is_plain).take(64).collect();
    ensure!(!name.is_empty(), "this computer has no name. Use --computer NAME");
    Ok(name)
}

fn list(path: &Path) -> Result<()> {
    let Some(ring) = file::load(path)? else {
        eprintln!("This computer has no key ring. To join a database: honk login add");
        return Ok(());
    };
    for entry in &ring.entries {
        let Of { address, name, computer, .. } = &entry.of;
        let more = match name {
            None => "  did not finish: run honk login add again",
            Some(_) if entry.has_next() || entry.needs_new => "  needs new keys: honk login renew",
            Some(_) => "",
        };
        let name = name.as_deref().unwrap_or("-");
        term::line(format_args!("{address}  {name}  computer {computer}{more}"))?;
    }
    Ok(())
}

fn remove(path: &Path, place: &Place, login: Option<&str>) -> Result<()> {
    let old = file::load(path)?.context("this computer has no key ring")?;
    let (mut new, address) = (old.clone(), place.id()?);
    let of = select(&mut new, &address, login)?.of.clone();
    new.entries.retain(|entry| entry.of != of);
    file::save(path, Some(&old), &new)?;
    term::line(format_args!("removed the keys for {address}"))?;
    if let Some(name) = of.name {
        eprintln!(
            "The server still knows this computer. An admin removes it there with: honk user forget \
             {} {name} {}",
            place.address, of.computer
        );
    }
    Ok(())
}

fn set_certificate(path: &Path, place: &Place, file: &Path, login: Option<&str>) -> Result<()> {
    ensure!(!matches!(place.address, Address::Socket(_)), "a socket has no certificate");
    let certificate = Some(hex(&identity::certificate(file)?));
    let old = file::load(path)?.context("this computer has no key ring")?;
    let (mut new, address) = (old.clone(), place.id()?);
    let entry = select(&mut new, &address, login)?;
    let opener = open_ring(path, true, NEEDS_TERMINAL)?;
    entry.set_of(Of { certificate, ..entry.of.clone() }, &opener)?;
    file::save(path, Some(&old), &new)?;
    term::line(format_args!("{address}: the key ring has the new certificate"))?;
    Ok(())
}

fn set_password(path: &Path) -> Result<()> {
    let old = file::load(path)?.context("this computer has no key ring")?;
    let opener = open_ring(path, true, NEEDS_TERMINAL)?;
    eprintln!("Now the new password.");
    let password: Zeroizing<String> = prompt::new_password()?;
    let (new, opener) = old.with_password(&opener, &password)?;
    file::save(path, Some(&old), &new)?;
    term::line(format_args!("the key ring has the new password"))?;
    renew(path, Some(opener))
}

/// Makes new keys at each server that answers, and names the others.
fn renew(path: &Path, opener: Option<file::Opener>) -> Result<()> {
    let opener = opener.map_or_else(|| open_ring(path, true, NEEDS_TERMINAL), Ok)?;
    let ring = file::load(path)?.context("this computer has no key ring")?;
    let mut failed = Vec::new();
    for entry in ring.entries.iter().filter(|entry| entry.of.name.is_some()) {
        let of = &entry.of;
        let result = Place::from_id(&of.address).and_then(|place| {
            let link = connect(&place, of.certificate()?, Questions::Terminal)?;
            let access = Access::with_keys(link, place, &entry.keys(&opener)?)?;
            join::renew(&mut Client::new(access)?, path, &opener, of)
        });
        match result {
            Ok(()) => term::line(format_args!("{}: new keys", of.address))?,
            Err(error) => {
                eprintln!("{}: {}", of.address, term::one_line(&format!("{error:#}")));
                failed.push(of.address.as_str());
            }
        }
    }
    if !failed.is_empty() {
        bail!(
            "these databases still accept the old keys: {}. A copy of the key ring with an old password \
             still opens them. Run honk login renew when they answer, or ask an admin to run honk \
             user forget",
            failed.join(", ")
        );
    }
    Ok(())
}
