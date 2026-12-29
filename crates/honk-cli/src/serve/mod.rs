//! `honk serve`: one database for many clients, over HTTP and MCP.
//!
//! The server uses HTTP/1.1 only. It is simple, and attacks on the streams of HTTP/2 cannot occur.

mod api;
mod backups;
mod clock;
pub mod confirm;
mod errors;
mod export;
pub mod guard;
pub mod held;
mod info;
pub mod io;
mod labels;
pub mod limits;
pub mod listen;
mod load;
mod metrics;
mod notify;
mod people;
pub mod pictures;
pub mod place;
mod planned;
#[cfg(any(windows, test))]
mod proof;
mod repeat;
mod request;
mod role_check;
mod route;
pub mod rules;
mod schema;
pub mod socket;
#[cfg(test)]
mod tests;
pub mod tls;
mod views;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Result, bail};
use honk_core::{Database, Timestamp};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::task::JoinSet;

use crate::log;
use crate::mcp::docs::WebAddress;
use crate::users::Users;
use api::App;
use backups::Backups;
use guard::Hosts;
use limits::Limits;
use listen::{Incoming, Listeners};
use request::Peer;
use tls::Tls;

/// The time for a TLS handshake, and for the head of a request. It also ends idle connections.
const HEAD_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// The time that running requests get after a stop signal. It is longer than a query can take.
const STOP_TIME: Duration = Duration::from_secs(35);
const MAX_HEAD: usize = 16 << 10;
/// The time between two looks at the database and at the certificate files.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// A disk that needs more time than this is not ready.
const LOOK_TIME: Duration = Duration::from_secs(5);
/// The networks with a line of their own in the log after each look.
const MAX_REPORTED: usize = 20;

#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// The address and the port. Another address than 127.0.0.1 needs TLS. Without --socket, the
    /// default is 127.0.0.1:7600
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Listen on the Unix socket honk.sock in this folder. Only programs of the same user can use
    /// it. Without --listen, the server then has no port. On Windows, it is a port of this computer
    /// that only programs of the same user can use
    #[arg(long, value_name = "DIR")]
    socket: Option<PathBuf>,
    /// The certificate chain as a PEM file. A changed file is used without a new start
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// The private key as a PEM file
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// Allow other computers without TLS. They send tokens and data that others can read. Use it
    /// only behind a proxy that adds TLS
    #[arg(long)]
    without_tls: bool,
    /// Allow a database on a network disk, where a lock or a sync may not work
    #[arg(long)]
    allow_network_disk: bool,
    /// Let an admin token write backups to this directory
    #[arg(long)]
    backup_dir: Option<PathBuf>,
    /// Let the group of the directory of --backup-dir read the backups, for a service that runs as
    /// another user and takes them away
    #[cfg(unix)]
    #[arg(long, requires = "backup_dir")]
    backup_group_read: bool,
    /// The memory for the server in MiB. The default is the limit of the container or service, or
    /// 1024. It is at most 70% of the computer
    #[arg(long, value_parser = clap::value_parser!(u32).range(256..))]
    memory: Option<u32>,
    /// A name that clients use for this server, for example db.example.com. The
    /// address of the server always works
    #[arg(long = "host", value_name = "NAME", value_parser = host)]
    hosts: Vec<String>,
    /// The address of the web app, for example <https://localhost:7700>. A citation from the documents is
    /// then a link that opens the section there. It needs `honk web` with --tls-cert
    #[arg(long, value_name = "ADDRESS")]
    web_address: Option<WebAddress>,
    /// The requests that one token can send in a second. 0 means no limit
    #[arg(long, default_value_t = limits::RATE)]
    rate: u32,
    #[command(flatten)]
    views: views::Args,
}

/// Refuses a name with a scheme, a port or a user, because no request would fit it.
fn host(name: &str) -> Result<String, String> {
    let is_address = name.parse::<IpAddr>().is_ok();
    let is_name = |name: &str| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    };
    if is_address || is_name(name) {
        return Ok(name.to_owned());
    }
    Err("write only the name, for example db.example.com, without https:// and without a port"
        .into())
}

/// Why the server stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    Stopping,
    /// Another program has the port on the address of IPv6, which came after the start.
    Taken,
    /// A sync failed, so nobody knows what is on the disk. Only a new start can tell.
    Failed,
}

/// The warning for a server whose user is `root`. An error in it could then reach the complete
/// computer.
#[cfg(unix)]
fn root_warning(user: u32) -> Option<&'static str> {
    (user == 0).then_some(
        "honk serve is running as root. Run it as an ordinary user that owns only the database \
         folder.",
    )
}

/// `open` gets the path of the database and the bytes for the page cache.
pub fn run(args: Args, open: impl FnOnce(&Path, usize) -> Result<Database>) -> Result<()> {
    #[cfg(unix)]
    if let Some(warning) = root_warning(rustix::process::geteuid().as_raw()) {
        eprintln!("{warning}");
    }
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(Tls::load(cert, key)?),
        _ => None,
    };
    let default = SocketAddr::from((Ipv4Addr::LOCALHOST, 7600));
    let listen = args.listen.or_else(|| args.socket.is_none().then_some(default));
    if listen.is_none() && tls.is_some() {
        bail!("a socket has no TLS: add --listen, or remove --tls-cert and --tls-key");
    }
    let public = listen.filter(|address| !address.ip().is_loopback());
    if let Some(address) = public
        && tls.is_none()
        && !args.without_tls
    {
        bail!(
            "{address} is open to other computers. Add --tls-cert and --tls-key, or --without-tls when \
             a proxy adds TLS"
        );
    }
    let mut limits =
        Limits::new(args.memory.map_or_else(place::memory, |mib| u64::from(mib) << 20));
    limits.rate = args.rate;
    let db = open(&args.db, limits.cache)?;
    if let Some(kind) = place::network_disk(&args.db)?
        && !args.allow_network_disk
    {
        bail!(
            "{} is on {kind}, where a lock or a sync may not work. Use a local disk, or \
             --allow-network-disk",
            args.db.display()
        );
    }
    #[cfg(unix)]
    let for_group = args.backup_group_read;
    #[cfg(not(unix))]
    let for_group = false;
    let backups = args.backup_dir.map(|dir| Backups::new(dir, for_group)).transpose()?;
    let users = Users::of(&args.db);
    if users.is_empty() {
        eprintln!("there are no users yet: honk user add {} NAME", args.db.display());
    }
    let runtime = new_runtime()?;
    if public.is_some() && args.hosts.is_empty() {
        eprintln!("clients can use this server only under its address: add --host NAME for a name");
    }
    let views = views::Board::open(args.views, &db, &args.db, limits.query_memory);
    let mut app = App::new(db, args.db, users, limits, backups, args.web_address);
    app.views = views;
    app.hosts = Hosts::new(args.hosts);
    let state = runtime.block_on(async {
        let listeners = Listeners::open(listen, args.socket.as_deref()).await?;
        notify::ready()?;
        serve(listeners, tls, app, stop_signal()).await
    });
    end(runtime, state)
}

/// Serves until `stop` ends or the disk fails, and then finishes the running requests.
async fn serve(
    mut listeners: Listeners,
    tls: Option<Tls>,
    mut app: App,
    stop: impl Future<Output = ()>,
) -> Result<State> {
    let tls = tls.map(Arc::new);
    let addresses = listeners.addresses()?;
    let first = addresses.first().filter(|first| first.ip().is_loopback());
    app.hosts.local_port = first.map(SocketAddr::port);
    app.hosts.tls.clone_from(&tls);
    if listeners.socket.is_some() {
        app.limits.keep_for_socket();
    }
    let app = Arc::new(app);
    let mut state = app.state.subscribe();
    let scheme = if tls.is_some() { "https" } else { "http" };
    let show = |at: &SocketAddr| format!("{scheme}://{at}");
    let socket =
        listeners.socket.as_ref().map(|socket| format!("unix:{}", socket.path().display()));
    let shown: Vec<_> = addresses.iter().map(show).chain(socket).collect();
    log::line(&serde_json::json!({
        "event": "start", "address": shown.first(), "also": shown.get(1..)
    }));
    // The clients of such a role get only an error, which does not tell them why.
    for role in app.db.read()?.catalog().broken_roles() {
        log::line(&serde_json::json!({
            "event": "broken role", "role": role.name, "reason": role.reason
        }));
    }
    if listeners.is_without_ipv6 {
        log::line(&serde_json::json!({
            "event": "no IPv6", "text": "this computer has no IPv6, so the server uses only IPv4"
        }));
    }
    let watch = tokio::spawn(watch(Arc::clone(&app), tls.clone()));
    let planned = tokio::spawn(planned::run_all(Arc::clone(&app)));
    let mut connections = JoinSet::new();
    tokio::pin!(stop);
    let mut look = tokio::time::interval(LOOK_AGAIN);
    loop {
        let accepted = tokio::select! {
            accepted = listeners.accept() => Some(accepted),
            () = &mut stop => {
                // A failed disk is the more important reason.
                app.state.send_if_modified(|state| {
                    let is_running = *state == State::Running;
                    if is_running {
                        *state = State::Stopping;
                    }
                    is_running
                });
                break;
            }
            _ = state.wait_for(|state| *state != State::Running) => break,
            Some(_) = connections.join_next() => continue,
            _ = look.tick(), if listeners.is_without_ipv6 => None,
        };
        let Some(accepted) = accepted else {
            match listeners.take_ipv6().await {
                Ok(None) => {}
                Ok(Some(address)) => log::line(&serde_json::json!({
                    "event": "IPv6", "address": show(&address)
                })),
                Err(error) => {
                    log::error(&format!("{error:#}"));
                    app.state.send_if_modified(|state| {
                        let is_running = *state == State::Running;
                        if is_running {
                            *state = State::Taken;
                        }
                        is_running
                    });
                    break;
                }
            }
            continue;
        };
        let Ok(incoming) = accepted else {
            // Usually there are too many open files. Some connections must end first.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let peer = match &incoming {
            Incoming::Port(stream, from) => {
                let _ = stream.set_nodelay(true);
                let local = stream.local_addr().ok().map(|address| address.ip());
                Peer { from: from.ip(), local, is_socket: false }
            }
            Incoming::Socket(_) => {
                Peer { from: Ipv4Addr::LOCALHOST.into(), local: None, is_socket: true }
            }
        };
        // Without a free place, the new connection closes. The others continue.
        let place = if peer.is_socket {
            app.limits.socket_connection()
        } else {
            app.limits.connection(peer.from)
        };
        let Some(place) = place else { continue };
        let (app, acceptor) = (Arc::clone(&app), tls.as_ref().map(|tls| tls.acceptor()));
        connections.spawn(async move {
            let _place = place;
            match (incoming, acceptor) {
                (Incoming::Socket(stream), _) => connection(stream, peer, app).await,
                (Incoming::Port(stream, _), None) => connection(stream, peer, app).await,
                (Incoming::Port(stream, _), Some(acceptor)) => {
                    let handshake = tokio::time::timeout(HEAD_TIME, acceptor.accept(stream));
                    if let Ok(Ok(stream)) = handshake.await {
                        connection(stream, peer, app).await;
                    }
                }
            }
        });
    }
    notify::stopping();
    drop(listeners);
    watch.abort();
    planned.abort();
    // A change of many records would need more time than the stop has. Nothing of it is saved.
    app.is_stopping.store(true, Ordering::Relaxed);
    let all = async { while connections.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(STOP_TIME, all).await;
    let last = *app.state.borrow();
    log::line(&serde_json::json!({
        "event": "stop", "reason": format!("{last:?}").to_lowercase()
    }));
    Ok(last)
}

/// The least memory for one of several databases of `honk web-view`, when the computer has it.
const LEAST_SHARE: u64 = 512 << 20;

/// The server of `honk web-view`: only on a socket, with tokens from another place.
pub struct Private {
    db: Database,
    path: PathBuf,
    limits: Limits,
}

impl Private {
    /// `among` is the number of databases that one command opens. Each has its server, and they share the
    /// memory. A server with less than [`LEAST_SHARE`] would take only small requests.
    pub fn open(
        path: &Path,
        among: u8,
        open: impl FnOnce(&Path, usize) -> Result<Database>,
    ) -> Result<Self> {
        let all = place::memory();
        let share = (all / u64::from(among.max(1))).max(LEAST_SHARE).min(all);
        let limits = Limits::new(share);
        let db = open(path, limits.cache)?;
        if let Some(kind) = place::network_disk(path)? {
            bail!(
                "{} is on {kind}, where a lock or a sync may not work. Use a local disk",
                path.display()
            );
        }
        Ok(Self { db, path: path.into(), limits })
    }

    /// The open database, for its owner.
    pub fn database(&self) -> Database {
        self.db.clone()
    }

    /// Runs until `stop`. The socket is in the folder `dir`, and the users are beside the path `users`.
    pub fn run(
        self,
        dir: &Path,
        users: &Path,
        ready: tokio::sync::oneshot::Sender<()>,
        stop: impl Future<Output = ()>,
    ) -> Result<()> {
        let runtime = new_runtime()?;
        let views = views::Board::of_owner(&self.db, &self.path, self.limits.query_memory);
        let mut app = App::new(self.db, self.path, Users::of(users), self.limits, None, None);
        app.views = views;
        let state = runtime.block_on(async {
            let listeners = Listeners::open(None, Some(dir)).await?;
            // The socket takes connections from now on.
            let _ = ready.send(());
            serve(listeners, None, app, stop).await
        });
        end(runtime, state)
    }
}

fn new_runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(limits::THREADS)
        .build()?)
}

fn end(runtime: tokio::runtime::Runtime, state: Result<State>) -> Result<()> {
    // A backup that still runs has the name of a partial one. Do not wait for it.
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    match state? {
        State::Failed => bail!("the disk failed during a commit, so the server stopped"),
        State::Taken => bail!("the server cannot take its port on [::1], so it stopped"),
        _ => Ok(()),
    }
}

/// A server for the tests of the web app, on a socket in the folder `dir`. It runs until its task
/// ends.
#[cfg(test)]
pub async fn run_for_test(
    db: Database,
    path: PathBuf,
    dir: PathBuf,
    ready: tokio::sync::oneshot::Sender<()>,
) {
    let listeners = Listeners::open(None, Some(&dir)).await.unwrap();
    ready.send(()).unwrap();
    let app = App::new(db, path.clone(), Users::of(&path), Limits::new(256 << 20), None, None);
    let _ = serve(listeners, None, app, std::future::pending()).await;
}

/// Looks at the files again and again, so that no request must wait for a slow disk.
async fn watch(app: Arc<App>, tls: Option<Arc<Tls>>) {
    loop {
        let (look, files) = (Arc::clone(&app), tls.clone());
        let look = tokio::task::spawn_blocking(move || {
            if let Some(tls) = files {
                tls.refresh();
            }
            look.can_read()
        });
        tokio::pin!(look);
        let result = tokio::time::timeout(LOOK_TIME, look.as_mut()).await;
        report_wrong_tokens(&app);
        let is_late = result.is_err();
        app.is_ready.store(matches!(result, Ok(Ok(true))), Ordering::Relaxed);
        if is_late {
            // One look at a time, or they would take all threads.
            let _ = look.await;
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

/// One line for all refused tries of a network, because a line for each could fill the disk.
fn report_wrong_tokens(app: &App) {
    let line = |from: String, count: u64| {
        log::line(&serde_json::json!({
            "time": Timestamp::now().to_string(),
            "event": "too many wrong tokens", "from": from, "refused": count,
        }));
    };
    let mut all = app.logins.report();
    all.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let others = all.split_off(all.len().min(MAX_REPORTED));
    for (network, count) in all {
        line(network.map_or_else(|| "others".into(), |network| network.to_string()), count);
    }
    if !others.is_empty() {
        line("others".into(), others.iter().map(|(_, count)| count).sum());
    }
}

async fn connection<S>(stream: S, peer: Peer, app: Arc<App>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut state = app.state.subscribe();
    let service = service_fn(move |request| {
        let app = Arc::clone(&app);
        async move { Ok::<_, std::convert::Infallible>(request::answer(app, peer, request).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEAD_TIME)
        .max_header_size(MAX_HEAD)
        .max_buf_size(4 * MAX_HEAD)
        .serve_connection(TokioIo::new(io::Timed::new(stream)), service);
    tokio::pin!(connection);
    // An error here is a client that went away or that sent no HTTP.
    let is_done = tokio::select! {
        _ = connection.as_mut() => true,
        _ = state.wait_for(|state| *state != State::Running) => false,
    };
    if !is_done {
        connection.as_mut().graceful_shutdown();
        let _ = connection.await;
    }
}

#[cfg(unix)]
pub fn stop_signal() -> impl Future<Output = ()> {
    use tokio::signal::unix::{SignalKind, signal};
    // A container and systemd send SIGTERM. From this call on, no signal is lost.
    let all = [SignalKind::terminate(), SignalKind::interrupt()].map(|kind| signal(kind).ok());
    async move {
        let [terminate, interrupt] = all.map(|signal| async {
            match signal {
                Some(mut signal) => drop(signal.recv().await),
                None => std::future::pending().await,
            }
        });
        tokio::select! {
            () = terminate => {}
            () = interrupt => {}
        }
    }
}

/// Ctrl-C, Ctrl-Break, and the end of the computer. From this call on, no signal is lost.
#[cfg(windows)]
pub fn stop_signal() -> impl Future<Output = ()> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_shutdown};
    let (stop, pause, end) = (ctrl_c(), ctrl_break(), ctrl_shutdown());
    async move {
        let (Ok(mut stop), Ok(mut pause), Ok(mut end)) = (stop, pause, end) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = stop.recv() => {}
            _ = pause.recv() => {}
            _ = end.recv() => {}
        }
    }
}
