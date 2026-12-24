//! `lobster serve`: one database for many clients, over HTTP and MCP.
//!
//! The server uses HTTP/1.1 only. It is simple, and attacks on the streams of HTTP/2 cannot occur.

mod api;
pub mod held;
pub mod io;
pub mod limits;
mod metrics;
pub mod place;
mod planned;
mod route;
#[cfg(test)]
mod tests;
pub mod tls;

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use lobster_core::Database;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

use crate::log;
use crate::token::Tokens;
use api::App;
use limits::Limits;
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

#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// The address and the port. Another address than 127.0.0.1 needs TLS
    #[arg(long, default_value = "127.0.0.1:7600")]
    listen: SocketAddr,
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
    /// The memory for the server in MiB. The default is the limit of the container or service, or
    /// 1024. It is at most 70% of the computer
    #[arg(long, value_parser = clap::value_parser!(u32).range(256..))]
    memory: Option<u32>,
}

/// Why the server stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    Stopping,
    /// A sync failed, so nobody knows what is on the disk. Only a new start can tell.
    Failed,
}

/// `open` gets the path of the database and the bytes for the page cache.
pub fn run(args: Args, open: impl FnOnce(&Path, usize) -> Result<Database>) -> Result<()> {
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(Tls::load(cert, key)?),
        _ => None,
    };
    if tls.is_none() && !args.listen.ip().is_loopback() && !args.without_tls {
        bail!(
            "{} is open to other computers. Add --tls-cert and --tls-key, or --without-tls when \
             a proxy adds TLS",
            args.listen
        );
    }
    let limits = Limits::new(args.memory.map_or_else(place::memory, |mib| u64::from(mib) << 20));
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
    if let Some(dir) = &args.backup_dir
        && !dir.is_dir()
    {
        bail!("{} is not a directory", dir.display());
    }
    let tokens = Tokens::of(&args.db);
    if tokens.is_empty() {
        eprintln!("there are no tokens yet: lobster token add {} NAME", args.db.display());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(limits::THREADS)
        .build()?;
    let app = App::new(db, args.db, tokens, limits, args.backup_dir);
    let state = runtime.block_on(async {
        let listener = TcpListener::bind(args.listen)
            .await
            .with_context(|| format!("cannot listen on {}", args.listen))?;
        serve(listener, tls, app, stop_signal()).await
    });
    // A backup that still runs has the name of a partial one. Do not wait for it.
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    match state? {
        State::Failed => bail!("the disk failed during a commit, so the server stopped"),
        _ => Ok(()),
    }
}

/// Serves until `stop` ends or the disk fails, and then finishes the running requests.
async fn serve(
    listener: TcpListener,
    tls: Option<Tls>,
    app: App,
    stop: impl Future<Output = ()>,
) -> Result<State> {
    let (app, tls) = (Arc::new(app), tls.map(Arc::new));
    let mut state = app.state.subscribe();
    let scheme = if tls.is_some() { "https" } else { "http" };
    log::line(&serde_json::json!({
        "event": "start", "address": format!("{scheme}://{}", listener.local_addr()?)
    }));
    let watch = tokio::spawn(watch(Arc::clone(&app), tls.clone()));
    let planned = tokio::spawn(planned::run_all(Arc::clone(&app)));
    let mut connections = JoinSet::new();
    tokio::pin!(stop);
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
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
        };
        let Ok((stream, from)) = accepted else {
            // Usually there are too many open files. Some connections must end first.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let from = from.ip();
        // Without a free place, the new connection closes. The others continue.
        let Some(place) = app.limits.connection(from) else { continue };
        let _ = stream.set_nodelay(true);
        let (app, acceptor) = (Arc::clone(&app), tls.as_ref().map(|tls| tls.acceptor()));
        connections.spawn(async move {
            let _place = place;
            match acceptor {
                None => connection(stream, from, app).await,
                Some(acceptor) => {
                    let handshake = tokio::time::timeout(HEAD_TIME, acceptor.accept(stream));
                    if let Ok(Ok(stream)) = handshake.await {
                        connection(stream, from, app).await;
                    }
                }
            }
        });
    }
    drop(listener);
    watch.abort();
    planned.abort();
    let all = async { while connections.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(STOP_TIME, all).await;
    let last = *app.state.borrow();
    log::line(&serde_json::json!({
        "event": "stop", "reason": format!("{last:?}").to_lowercase()
    }));
    Ok(last)
}

/// A server for the tests of the web app. It runs until its task ends.
#[cfg(test)]
pub async fn run_for_test(listener: TcpListener, tls: Option<Tls>, db: Database, path: PathBuf) {
    let app = App::new(db, path.clone(), Tokens::of(&path), Limits::new(256 << 20), None);
    let _ = serve(listener, tls, app, std::future::pending()).await;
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
        let is_late = result.is_err();
        app.is_ready.store(matches!(result, Ok(Ok(true))), Ordering::Relaxed);
        if is_late {
            // One look at a time, or they would take all threads.
            let _ = look.await;
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

async fn connection<S>(stream: S, from: IpAddr, app: Arc<App>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut state = app.state.subscribe();
    let service = service_fn(move |request| {
        let app = Arc::clone(&app);
        async move { Ok::<_, std::convert::Infallible>(api::answer(app, from, request).await) }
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
pub async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    // A container and systemd send SIGTERM.
    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        },
        Err(_) => drop(tokio::signal::ctrl_c().await),
    }
}

#[cfg(not(unix))]
pub async fn stop_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
