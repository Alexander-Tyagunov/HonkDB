//! `honk web`: the app in a browser, for a database that `honk serve` has open.
//!
//! The browser never gets a token of the database server. This server has it in its memory while a
//! person is signed in, and sends the requests of the page with it. It never opens the database.

pub mod accounts;
pub(crate) mod api;
pub(crate) mod builds;
pub(crate) mod chunks;
mod clock;
pub(crate) mod content;
#[cfg_attr(not(unix), allow(dead_code, reason = "honk web-view does not work there"))]
pub mod databases;
mod entry;
mod errors;
pub mod files;
mod guard;
#[cfg_attr(not(unix), allow(dead_code, reason = "honk web-view does not work there"))]
pub mod home;
pub(crate) mod identity;
mod lane;
mod limits;
pub(crate) mod listen;
pub(crate) mod memory;
mod pages;
pub mod password;
mod people;
pub(crate) mod places;
mod plot;
pub(crate) mod plot_data;
mod plot_files;
pub(crate) mod plot_form;
pub(crate) mod ports;
pub(crate) mod prompt;
mod proofs;
mod record_files;
mod role_limits;
pub(crate) mod route;
pub(crate) mod secret;
mod sessions;
pub mod sizes;
#[cfg(all(test, unix))]
pub mod tests;
mod throttle;
pub mod transfer;
mod upload;
pub(crate) mod upstream;
pub(crate) mod user;
mod wanted;

use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
#[cfg(unix)]
use std::{io::BufRead, sync::mpsc::SyncSender, thread};

use anyhow::{Result, bail};
#[cfg(unix)]
use {tokio::sync::oneshot, zeroize::Zeroizing};

use crate::log;
use crate::serve::stop_signal;
use crate::serve::tls::Tls;
use crate::token::{hex, random};
use accounts::Accounts;
use api::App;
use clock::Clock;
use guard::Site;
use identity::Server;
use memory::Memory;
use ports::Ports;
use upload::Files;
use upstream::Upstream;
// For `honk web-view`.
#[cfg(unix)]
use {
    databases::Shown,
    home::{Home, Side, link::Link},
};

/// How long the process of a database can work after its start page is gone.
#[cfg(unix)]
const END_TIME: Duration = Duration::from_secs(15);
/// The time between two looks at the certificate files and at old sessions.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// For requests and answers that are in the memory at one time. The files of records have a part of the
/// half that is left, see [`upload::Reads`].
const MEMORY: usize = 1 << 30;

/// For the passwords and the files.
pub const BLOCKING_THREADS: usize = 16;

#[derive(clap::Args)]
pub struct Args {
    /// The database. This command does not open it, and reads only the accounts beside it
    #[arg(value_parser = crate::remote::local())]
    db: PathBuf,
    /// The directory with the socket of `honk serve`, from its option --socket. Both programs
    /// must run as the same user
    #[arg(long, required_unless_present = "server", conflicts_with = "server")]
    socket: Option<PathBuf>,
    /// The address of `honk serve`, when it uses TLS and not a socket
    #[arg(long, requires = "server_cert")]
    server: Option<SocketAddr>,
    /// The certificate of `honk serve` as a PEM file. No other server gets a token
    #[arg(long, requires = "server")]
    server_cert: Option<PathBuf>,
    /// The port for browsers on this computer. The app always uses both 127.0.0.1 and `::1`
    #[arg(long, default_value = "127.0.0.1:7700")]
    listen: SocketAddr,
    /// The certificate chain for browsers as a PEM file
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// The private key for browsers as a PEM file
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
}

pub fn run(args: Args) -> Result<()> {
    run_after(user::check_start, args)
}

/// The look at the user comes before all others, so root opens no file and no port.
fn run_after(check_user: impl FnOnce() -> Result<()>, args: Args) -> Result<()> {
    check_user()?;
    check_listen(args.listen)?;
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(Tls::load(cert, key)?),
        _ => None,
    };
    let accounts = Accounts::of(&args.db);
    if accounts.check()? == 0 {
        eprintln!("there are no accounts yet: honk web-account add {} NAME", args.db.display());
    }
    let server = match (args.socket, args.server, args.server_cert) {
        (Some(dir), None, None) => Server::socket(dir)?,
        (None, Some(address), Some(cert)) => Server::pinned(address, &cert)?,
        _ => bail!("use --socket, or --server with --server-cert"),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(BLOCKING_THREADS)
        .build()?;
    let result = runtime.block_on(async {
        let ports = Ports::open(args.listen.port())?;
        let app = make_app(&ports, tls.is_some(), accounts, server, MEMORY)?;
        // Not in the log: a log can go to other people and programs.
        writeln!(io::stdout(), "Open this address in a browser: {}", app.site.address())?;
        serve(ports, tls, Arc::new(app), stop_signal()).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    result
}

fn make_app(
    ports: &Ports,
    is_tls: bool,
    accounts: Accounts,
    server: Server,
    memory: usize,
) -> Result<App> {
    let label = hex(&random::<16>()?);
    let site = Site::new(ports.port(), (!is_tls).then_some(&label));
    let files = Files::new(std::env::current_exe()?);
    let (upstream, memory) = (Upstream::new(server), Memory::new(memory));
    Ok(App::new(site, accounts, upstream, memory, files, Clock::default()))
}

/// Refuses root, before anything opens a file or a port.
#[cfg(unix)]
pub fn refuse_root() -> Result<()> {
    user::check_start()
}

/// The web app for `honk web-view`, on a port that the system selects. `show` gets the address when a
/// browser can open it. `among` is the number of databases that the command opened, which share the memory.
/// With `led`, the start page of the command signs people in, and its end stops this too.
#[cfg(unix)]
pub async fn run_here(
    accounts: Accounts,
    server: Server,
    led: Option<Led>,
    among: u8,
    show: impl FnOnce(String) -> Result<()>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let ports = Ports::open(0)?;
    let memory = (MEMORY / usize::from(among.max(1))).max(MEMORY / 2);
    let mut app = make_app(&ports, false, accounts, server, memory)?;
    let link = led.map(|Led { name, password, input, out, roles }| {
        let (sessions, databases) = (Arc::clone(&app.sessions), Arc::clone(&app.databases));
        (Arc::new(Link::new(name, password, out, sessions, databases, roles)), input)
    });
    app.link = link.as_ref().map(|(link, _)| Arc::clone(link));
    show(app.site.address())?;
    let start_page_ends = async {
        let Some((link, input)) = link else { return std::future::pending().await };
        let (ended, is_ended) = oneshot::channel::<()>();
        thread::spawn(move || {
            if let Err(error) = link.read(input) {
                log::error(&format!("the start page sent something wrong: {error:#}"));
            }
            drop(ended);
            // The start page can be gone after a crash. Then nobody else ends a process that hangs, and it
            // would keep the database.
            thread::sleep(END_TIME);
            std::process::exit(1);
        });
        let _ = is_ended.await;
    };
    let stop = async {
        tokio::select! {
            () = stop => {}
            () = start_page_ends => {}
        }
    };
    serve(ports, None, Arc::new(app), stop).await
}

/// The connection to the start page, for one of several databases.
#[cfg(unix)]
pub struct Led {
    /// The one account of the database, and its password.
    pub name: &'static str,
    pub password: Zeroizing<String>,
    /// What the start page says.
    pub input: Box<dyn BufRead + Send>,
    /// The lines for the start page.
    pub out: SyncSender<String>,
    /// For a file on this computer.
    pub roles: Option<Arc<dyn home::link::Roles>>,
}

/// The start page of several databases, on a port that the system selects.
#[cfg(unix)]
pub struct StartPage {
    ports: Ports,
    pub home: Arc<Home>,
    pub address: String,
}

#[cfg(unix)]
impl StartPage {
    /// Each database has its file, when it is on this computer.
    pub fn open(
        name: &str,
        password: &str,
        shown: Vec<(Shown, Option<PathBuf>)>,
    ) -> Result<(Self, Vec<Side>)> {
        let ports = Ports::open(0)?;
        let site = Site::new(ports.port(), Some(&hex(&random::<16>()?)));
        let address = site.address();
        let (home, sides) = Home::new(site, name, password, shown, Clock::default());
        Ok((Self { ports, home, address }, sides))
    }

    pub async fn serve(self, stop: impl Future<Output = ()>) -> Result<()> {
        let look = tokio::spawn(Arc::clone(&self.home).look());
        let result = listen::run(self.ports, None, &self.home, stop).await;
        look.abort();
        result
    }
}

/// Other computers cannot connect, also not with TLS, until two things are done: `honk serve`
/// follows the rules SRV-11, SRV-14, SRV-16, SRV-17 and SRV-24, and the process that reads uploaded
/// files runs in a sandbox of the system.
fn check_listen(listen: SocketAddr) -> Result<()> {
    if !cfg!(unix) {
        // Another program could share the port there.
        bail!("honk web works only on macOS and Linux");
    }
    if !listen.ip().is_loopback() {
        bail!(
            "{listen} is open to other computers. honk web works only on this computer until \
             the security rules SRV-11, SRV-14, SRV-16, SRV-17 and SRV-24 are complete in honk \
             serve, and the reader of uploaded files has a sandbox of the system. TLS does not \
             change this. Use 127.0.0.1"
        );
    }
    if ![IpAddr::from(Ipv4Addr::LOCALHOST), Ipv6Addr::LOCALHOST.into()].contains(&listen.ip()) {
        bail!("a browser does not look for the app at {}. Use 127.0.0.1", listen.ip());
    }
    Ok(())
}

async fn serve(
    ports: Ports,
    tls: Option<Tls>,
    app: Arc<App>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let tls = tls.map(Arc::new);
    let look = tokio::spawn(look(Arc::clone(&app), tls.clone()));
    let result = listen::run(ports, tls, &app, stop).await;
    look.abort();
    result
}

/// Reads changed certificates, and removes the tokens of sessions that are over.
async fn look(app: Arc<App>, tls: Option<Arc<Tls>>) {
    loop {
        tokio::time::sleep(LOOK_AGAIN).await;
        app.sessions.sweep();
        if let Some(link) = &app.link {
            link.report();
        }
        if let Some(tls) = tls.clone() {
            let _ = tokio::task::spawn_blocking(move || tls.refresh()).await;
        }
    }
}
