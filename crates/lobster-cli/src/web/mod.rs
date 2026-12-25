//! `lobster web`: the app in a browser, for a database that `lobster serve` has open.
//!
//! The browser never gets a token of the database server. This server has it in its memory while a
//! person is signed in, and sends the requests of the page with it. It never opens the database.

pub mod accounts;
mod api;
mod builds;
mod chunks;
mod clock;
mod content;
mod entry;
mod errors;
pub mod files;
mod guard;
mod identity;
mod lane;
mod limits;
mod memory;
mod pages;
mod password;
mod people;
mod places;
mod plot;
mod plot_files;
mod plot_form;
mod ports;
mod prompt;
mod proofs;
mod record_files;
mod role_limits;
mod route;
mod secret;
mod sessions;
mod sizes;
#[cfg(test)]
mod tests;
mod throttle;
mod transfer;
mod upload;
mod upstream;
mod user;
mod wanted;

use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::log;
use crate::serve::io::Timed;
use crate::serve::stop_signal;
use crate::serve::tls::Tls;
use crate::token::{hex, random};
use accounts::Accounts;
use api::App;
use clock::Clock;
use guard::Site;
use identity::Server;
use memory::Memory;
use places::{Place, Places};
use ports::Ports;
use upload::Files;
use upstream::Upstream;

const HEAD_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const STOP_TIME: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 << 10;
/// The time between two looks at the certificate files and at old sessions.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// For requests and answers that are in the memory at one time. The files of records have a part of the
/// half that is left, see [`upload::Reads`].
const MEMORY: usize = 1 << 30;

#[derive(clap::Args)]
pub struct Args {
    /// The database. This command does not open it, and reads only the accounts beside it
    db: PathBuf,
    /// The directory with the socket of `lobster serve`, from its option --socket. Both programs
    /// must run as the same user
    #[arg(long, required_unless_present = "server", conflicts_with = "server")]
    socket: Option<PathBuf>,
    /// The address of `lobster serve`, when it uses TLS and not a socket
    #[arg(long, requires = "server_cert")]
    server: Option<SocketAddr>,
    /// The certificate of `lobster serve` as a PEM file. No other server gets a token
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
        eprintln!("there are no accounts yet: lobster web-account add {} NAME", args.db.display());
    }
    let server = match (args.socket, args.server, args.server_cert) {
        (Some(dir), None, None) => Server::socket(dir)?,
        (None, Some(address), Some(cert)) => Server::pinned(address, &cert)?,
        _ => bail!("use --socket, or --server with --server-cert"),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(16)
        .build()?;
    let result = runtime.block_on(async {
        let ports = Ports::open(args.listen.port())?;
        let label = hex(&random::<16>()?);
        let site = Site::new(ports.port(), tls.is_none().then_some(&label));
        // Not in the log: a log can go to other people and programs.
        writeln!(io::stdout(), "Open this address in a browser: {}", site.address())?;
        let files = Files::new(std::env::current_exe()?);
        let (upstream, memory) = (Upstream::new(server), Memory::new(MEMORY));
        let app = App::new(site, accounts, upstream, memory, files, Clock::default());
        serve(ports, tls, Arc::new(app), stop_signal()).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    result
}

/// Other computers cannot connect, also not with TLS, until two things are done: `lobster serve`
/// follows the rules SRV-11, SRV-14, SRV-16, SRV-17 and SRV-24, and the process that reads uploaded
/// files runs in a sandbox of the system.
fn check_listen(listen: SocketAddr) -> Result<()> {
    if !cfg!(unix) {
        // Another program could share the port there.
        bail!("lobster web works only on macOS and Linux");
    }
    if !listen.ip().is_loopback() {
        bail!(
            "{listen} is open to other computers. lobster web works only on this computer until \
             the security rules SRV-11, SRV-14, SRV-16, SRV-17 and SRV-24 are complete in lobster \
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
    mut ports: Ports,
    tls: Option<Tls>,
    app: Arc<App>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let tls = tls.map(Arc::new);
    let scheme = if tls.is_some() { "https" } else { "http" };
    log::line(&serde_json::json!({
        "event": "start", "address": format!("{scheme}://127.0.0.1:{}", ports.port())
    }));
    let look = tokio::spawn(look(Arc::clone(&app), tls.clone()));
    let (stopping, _) = watch::channel(false);
    let places = Arc::<Places>::default();
    let mut connections = JoinSet::new();
    tokio::pin!(stop);
    let failure = loop {
        let accepted = tokio::select! {
            accepted = ports.accept() => accepted,
            () = &mut stop => break None,
            Some(_) = connections.join_next() => continue,
        };
        let (stream, from) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => break Some(error),
        };
        let from = from.ip();
        let Some(place) = places.enter() else { continue };
        let _ = stream.set_nodelay(true);
        let (app, acceptor) = (Arc::clone(&app), tls.as_ref().map(|tls| tls.acceptor()));
        let stops = stopping.subscribe();
        connections.spawn(async move {
            let work = async {
                match acceptor {
                    None => connection(stream, from, app, &place, stops).await,
                    Some(acceptor) => {
                        let handshake = tokio::time::timeout(HEAD_TIME, acceptor.accept(stream));
                        if let Ok(Ok(stream)) = handshake.await {
                            connection(stream, from, app, &place, stops).await;
                        }
                    }
                }
            };
            tokio::select! {
                () = work => {}
                () = place.taken() => {}
            }
        });
    };
    look.abort();
    if let Some(error) = failure {
        // A browser can now reach another program at this port, so nothing here can continue.
        app.sessions.clear();
        connections.shutdown().await;
        log::line(&serde_json::json!({ "event": "stop", "error": format!("{error:#}") }));
        return Err(error);
    }
    drop(ports);
    stopping.send_replace(true);
    let all = async { while connections.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(STOP_TIME, all).await;
    log::line(&serde_json::json!({ "event": "stop" }));
    Ok(())
}

/// Reads changed certificates, and removes the tokens of sessions that are over.
async fn look(app: Arc<App>, tls: Option<Arc<Tls>>) {
    loop {
        tokio::time::sleep(LOOK_AGAIN).await;
        app.sessions.sweep();
        if let Some(tls) = tls.clone() {
            let _ = tokio::task::spawn_blocking(move || tls.refresh()).await;
        }
    }
}

async fn connection<S>(
    stream: S,
    from: IpAddr,
    app: Arc<App>,
    place: &Arc<Place>,
    mut stops: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |request| {
        let (app, place) = (Arc::clone(&app), Arc::clone(place));
        async move { Ok::<_, std::convert::Infallible>(api::answer(app, from, place, request).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEAD_TIME)
        .max_header_size(MAX_HEAD)
        .max_buf_size(4 * MAX_HEAD)
        .serve_connection(TokioIo::new(Timed::new(stream)), service);
    tokio::pin!(connection);
    // An error here is a client that went away or that sent no HTTP.
    let is_done = tokio::select! {
        _ = connection.as_mut() => true,
        _ = stops.wait_for(|stops| *stops) => false,
    };
    if !is_done {
        connection.as_mut().graceful_shutdown();
        let _ = connection.await;
    }
}
