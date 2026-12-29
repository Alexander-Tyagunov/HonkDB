//! `honk connection`: the saved connections of the desktop app and the web interface, for a terminal.

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Subcommand;
use honk_connections::access::{GOOGLE_KEY, new_user, user};
use honk_connections::fields::{Fields, PORT, SSH_PORT, SshFields, token_in};
use honk_connections::google::{Google, Machine, Signing, accept_key};
use honk_connections::label::Label;
use honk_connections::{Known, List, Origin, Proxy, Secrets, Vault};
use serde_json::{Value as Json, json};
use zeroize::Zeroizing;

use crate::remote::access::add_user;
use crate::remote::address::{Address, SAVED};
use crate::remote::client::{Access, Client};
use crate::remote::reach::reach;
use crate::remote::saved::{Entry, WayThere, all, find};
use crate::web::prompt::secret;
use crate::web::secret::ServerToken;
use crate::{field, frames, term};

#[derive(Subcommand)]
pub enum Command {
    /// Show the saved connections, and where each database is
    ///
    /// The word comes from the way of the connection. It is a help for you and no proof.
    List {
        /// One JSON object for each connection. It never has a token, a key or the user of SSH
        #[arg(long)]
        json: bool,
    },
    /// Save a connection to a server, after it worked one time
    ///
    /// The desktop app and the web interface show it too. The command asks for the token and for a password of SSH, and
    /// the store of the system keeps them.
    Add(Box<AddArgs>),
    /// Open a saved connection, as honk shell saved:NAME does
    Open { name: String },
    /// Take a connection out of the list, with its saved token. The database keeps its data
    Remove { name: String },
}

#[derive(clap::Args)]
pub struct AddArgs {
    /// A name that you like. Only this computer uses it
    name: String,
    /// The address of the server, or with --ssh the one that the SSH host sees. Then it is localhost without this
    #[arg(long, required_unless_present = "ssh")]
    host: Option<String>,
    /// The port of the server
    #[arg(long, default_value_t = PORT)]
    port: u16,
    /// Connect through SSH: [USER@]HOST[:PORT], with the real address of the computer
    #[arg(long, value_name = "HOST")]
    ssh: Option<String>,
    /// The private key for SSH
    #[arg(long, value_name = "FILE", requires = "ssh")]
    ssh_key: Option<PathBuf>,
    /// Ask for the password of SSH, or for the passphrase of the key
    #[arg(long, requires = "ssh")]
    ssh_password: bool,
    /// A tunnel of Google Cloud: the ID of the project. --ssh is then the name of the machine
    #[arg(long, value_name = "ID", requires_all = ["ssh", "google_zone"])]
    google_project: Option<String>,
    /// The zone of the machine
    #[arg(long, value_name = "ZONE", requires = "google_project")]
    google_zone: Option<String>,
    /// A command that connects its input and output with the SSH host, as `ProxyCommand` of SSH
    #[arg(long, value_name = "COMMAND", requires = "ssh", conflicts_with = "google_project")]
    ssh_proxy: Option<String>,
    /// The certificate of the server as a PEM file
    #[arg(long, value_name = "FILE")]
    server_cert: Option<PathBuf>,
    /// A private file with the token
    #[arg(long, value_name = "FILE")]
    token_file: Option<PathBuf>,
    /// Make a token on your own server, through SSH
    #[arg(long, requires = "ssh", conflicts_with = "token_file")]
    new_token: bool,
    /// Agree to the changes at the server and at Google
    #[arg(long)]
    yes: bool,
}

pub fn run(command: Command) -> Result<()> {
    let list = List::of_user();
    match command {
        Command::List { json } => {
            let all = all(&list)?;
            if json {
                for entry in &all {
                    term::line(format_args!("{}", shown(entry)))?;
                }
                return Ok(());
            }
            if all.is_empty() {
                eprintln!("There is no saved connection. Make one with honk connection add");
            }
            let width = all.iter().map(|entry| entry.name.chars().count()).max().unwrap_or(0);
            for entry in all {
                let place = match &entry.known {
                    Known::File(path) => path.display().to_string(),
                    Known::Cloud(place) => place.shown(),
                };
                let (name, place) = (term::one_line(&entry.name), term::one_line(&place));
                let origin = Origin::of(&entry.known).name();
                term::line(format_args!("{name:width$}  {origin:6}  {place}"))?;
            }
        }
        Command::Add(args) => args.run(&list)?,
        Command::Open { .. } => unreachable!("honk shell does this"),
        Command::Remove { name } => {
            let known = find(&list, &name)?;
            // The secrets come first: an entry without its token is better than a token that nobody sees.
            if let Known::Cloud(place) = &known {
                Vault::default().remove(place, &list).map_err(text)?;
            }
            list.remove(&known).map_err(text)?;
            list.labels().save(&known, &Label::default(), || list.read()).map_err(text)?;
            term::line(format_args!("removed {name}. The database keeps its data"))?;
        }
    }
    Ok(())
}

/// A connection for another program. The way of SSH stays out: its user, its key and its own command are nobody's
/// business there. The role is not in the list, because only the server knows it.
fn shown(Entry { name, known }: &Entry) -> Json {
    let origin = Origin::of(known);
    match known {
        Known::File(path) => {
            json!({ "name": name, "address": path, "where": origin, "path": path })
        }
        Known::Cloud(place) => json!({
            "name": name, "address": format!("{SAVED}{name}"), "where": origin,
            "host": place.host_name(), "port": place.port,
        }),
    }
}

fn text(error: String) -> anyhow::Error {
    anyhow!(error)
}

/// A program runs in another folder later.
fn full(path: Option<PathBuf>) -> Result<Option<PathBuf>> {
    let path = path.map(std::path::absolute).transpose()?;
    ensure!(path.as_ref().is_none_or(|path| path.is_file()), "there is no such file");
    Ok(path)
}

impl AddArgs {
    fn fields(&self) -> Result<Fields> {
        let google = self.google_project.clone().zip(self.google_zone.clone());
        let proxy = google
            .map(|(project, zone)| Proxy::Google(Google { project, zone }))
            .or_else(|| self.ssh_proxy.clone().map(Proxy::Command));
        let key = full(self.ssh_key.clone()).context("--ssh-key")?;
        let ssh = self.ssh.clone().map(|host| SshFields {
            host,
            port: SSH_PORT.to_string(),
            user: String::new(),
            key,
            proxy,
            settings: false,
        });
        Ok(Fields { host: self.host.clone().unwrap_or_default(), port: self.port.to_string(), ssh })
    }

    fn run(self: Box<Self>, list: &List) -> Result<()> {
        let label = Label { name: self.name.clone(), color: None }.cleaned();
        label.check().map_err(|error| anyhow!(error))?;
        ensure!(!label.name.is_empty(), "write a name for the connection");
        let is_there = |known: &Known| {
            all(list)
                .map(|all| all.iter().any(|one| one.name == label.name || one.known.is_same(known)))
        };
        let cert = full(self.server_cert.clone()).context("--server-cert")?;
        let place = self.fields()?.place(None, cert).map_err(|error| anyhow!(error))?;
        let known = Known::Cloud(place.clone());
        ensure!(known.is_possible(), "this address is not possible");
        if is_there(&known)? {
            bail!(
                "a connection with this name or this address is there already. See honk connection list"
            );
        }
        let machine = Machine::without_key(&place);
        let new_user = self.new_token.then(user);
        self.agree(machine.is_some(), new_user.as_deref())?;
        let ssh = match self.ssh_password {
            true => secret("Password of SSH, or passphrase of the key", "Use a key without one")?,
            false => Zeroizing::default(),
        };
        let mut way = WayThere { place, trusted: None, ssh, secret };
        if let Some(machine) = machine {
            let (user, key) = accept_key(&machine, &Signing::default()).map_err(text)?;
            way.place = way.place.with_login(&user, key);
        }
        let token = match (&self.token_file, new_user) {
            (Some(file), _) => Some(frames::store::token_text(file)?),
            (None, Some(user)) => Some(way.go(|to, ssh| add_user(to, &ssh, &user))?),
            (None, None) => None,
        };
        let reached = way.go(reach)?;
        let token = match token {
            Some(token) => token,
            None => secret("Token", "Use --token-file FILE, or --new-token for your own server")?,
        };
        let token = token_in(&token).context("this is not a token of honk serve")?;
        let place = way.place.with_proof(reached.known.clone());
        let server_token =
            ServerToken::new(token.clone()).context("this is not a token of honk serve")?;
        let address = Address::Saved(label.name.clone());
        Client::for_pages(Access::of(reached, server_token, address))?
            .check_role("A saved connection")?;

        let known = Known::Cloud(place.clone());
        list.add(&known).map_err(text)?;
        list.labels().save(&known, &label, || list.read()).map_err(text)?;
        Vault::default().save(&place, &Secrets { token, ssh: way.ssh }).map_err(text)?;
        if let Some(note) = Vault::default().note() {
            eprintln!("{note}");
        }
        let name = &label.name;
        term::line(format_args!("saved {name}. Open it with: honk shell \"{SAVED}{name}\""))?;
        Ok(())
    }

    /// Shows what changes outside of this computer, before anything changes.
    fn agree(&self, has_machine: bool, name: Option<&str>) -> Result<()> {
        let mut changes = Vec::new();
        if has_machine {
            changes.push(GOOGLE_KEY.to_owned());
        }
        if let Some(user) = name {
            changes.push(new_user(user, "add the connection again with --new-token"));
        }
        if changes.is_empty() || self.yes {
            return Ok(());
        }
        for change in &changes[..changes.len() - 1] {
            eprintln!("{change}");
        }
        let is_good =
            field::ask(&changes[changes.len() - 1], "Go on?", "honk connection add --yes")?;
        ensure!(is_good, "nothing changed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use honk_connections::Place;
    use honk_connections::place::{Net, Ssh};

    use super::*;

    #[test]
    fn the_list_for_programs_has_no_secret_way() {
        let of = |host: &str, ssh: Option<Ssh>| {
            let net = Some(Net { ssh, proof: Some("proof-1".into()) });
            let place = Place { host: host.into(), port: 7600, cert: None, login: None, net };
            shown(&Entry { name: place.host_name(), known: Known::Cloud(place) })
        };
        let ssh = |proxy| Ssh {
            host: "ann-the-user@db.example.com:2222".into(),
            key: Some("/home/ann/the-key".into()),
            settings: Some(false),
            proxy,
        };
        let far = of("127.0.0.1", Some(ssh(None)));
        assert_eq!((&far["host"], &far["where"]), (&json!("db.example.com"), &json!("Cloud")));
        assert_eq!(far["address"], "saved:db.example.com");
        let own = Proxy::Command("aws ssm start-session --the-command".into());
        let own = of("10.0.0.7", Some(ssh(Some(own))));
        assert_eq!((&own["host"], &own["where"]), (&json!("10.0.0.7"), &json!("AWS")));
        for text in [far.to_string(), own.to_string()] {
            for hidden in ["ann", "key", "2222", "command", "proof"] {
                assert!(!text.contains(hidden), "{hidden}: {text}");
            }
        }
    }
}
