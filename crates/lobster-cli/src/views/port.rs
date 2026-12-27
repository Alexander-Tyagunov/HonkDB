//! The only port that readers of live views need: it sends finished pages.
//!
//! Each stranger can send bytes to this program, so it has nothing worth taking. It knows no token
//! and no address of the database server, opens no connection, and only reads a [`Shelf`]. It never
//! starts work for the database, so many readers cost the database nothing.
//!
//! Its service gives it the open port and takes the network and the calls for new connections away, see
//! [`super::stream`]. So it registers no signals either: it has nothing to finish at its end.
//!
//! A page is for everybody who knows its name and reaches this port. Who that is, the owner decides
//! with the network. All refusals are one equal answer, so nobody learns which names were in use.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr, TcpListener as StdListener};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use lobster_plot::{empty_live_page, page_policy};
use lobster_views::{Id, Label, Shelf};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use super::stream::Stream;
use crate::log;
use crate::serve::limits::network;
use crate::serve::tls::Tls;
use crate::term::line;
use crate::web::user;
use crate::web_view::input_end;

/// All connections. Each one has at most one page and the buffer of a request in the memory.
const MOST: usize = 256;
/// The connections of one network, so that one reader cannot take all places.
const MOST_OF_ONE: usize = 64;
const MOST_HEAD: usize = 8 << 10;
/// For the handshake, the request and the complete answer. Then the connection ends in any case.
const TIME: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
const HEAD_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// The time until the next try when the system has no room for a connection.
const ROOM_TIME: Duration = Duration::from_millis(100);
/// The time between two looks at the files of the certificate.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// Files are small, so few threads read them.
const THREADS: usize = 4;
/// A request waits this long for its part of the traffic, and then gets "busy".
const TRAFFIC_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// An empty page asks again after this time.
const EMPTY_MINUTES: u32 = 60;

type Body = Full<Bytes>;

#[derive(clap::Args)]
pub struct Args {
    /// The folder for pages of `lobster serve`, from its option --views
    #[arg(long)]
    from: PathBuf,
    /// An address of this computer. For readers on other computers, a proxy or systemd has the open port
    #[arg(long, default_value = "127.0.0.1:7720", conflicts_with = "socket_from_system")]
    listen: SocketAddr,
    /// Take the open port from the standard input, as systemd gives it. The program then needs no
    /// network of its own
    #[arg(long)]
    socket_from_system: bool,
    /// The certificate chain as a PEM file
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// The private key as a PEM file
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// Allow a port of systemd that is open to other computers without TLS, because a proxy adds it
    #[arg(long, conflicts_with = "tls_cert", requires = "socket_from_system")]
    without_tls: bool,
    /// The most KiB that all readers together get in a second. A public port can cost traffic
    #[arg(long, default_value_t = 1024, value_parser = clap::value_parser!(u32).range(256..))]
    kib_per_second: u32,
    /// For another program: print the address or an error as one line of JSON, and stop when the
    /// standard input ends
    #[arg(long, conflicts_with = "socket_from_system")]
    app: bool,
}

pub fn run(args: &Args) -> Result<()> {
    let result = serve(args);
    // The other program shows it to a person.
    if args.app
        && let Err(error) = &result
    {
        line(format_args!("{}", serde_json::json!({ "error": format!("{error:#}") })))?;
    }
    result
}

fn serve(args: &Args) -> Result<()> {
    // Before all others, so root opens no file and no port.
    user::check_start()?;
    let shelf = Shelf::open(&args.from)?;
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(Tls::load(cert, key)?),
        _ => None,
    };
    let listener = if args.socket_from_system {
        let input = std::io::stdin().as_fd().try_clone_to_owned()?;
        StdListener::from(input)
    } else {
        let listener = StdListener::bind(args.listen);
        listener.with_context(|| format!("cannot listen on {}", args.listen))?
    };
    // The socket itself says where it is open, and not an option.
    let address = listener.local_addr().context("the standard input is not an open port")?;
    let is_here = address.ip().is_loopback();
    ensure!(
        is_here || args.socket_from_system,
        "{address} is open to other computers, and only the service of systemd keeps this program apart \
         from the database. Use 127.0.0.1 with a proxy in front of it"
    );
    ensure!(
        is_here || tls.is_some() || args.without_tls,
        "{address} is open to other computers. Add --tls-cert and --tls-key, or --without-tls when a \
         proxy adds TLS"
    );
    listener.set_nonblocking(true)?;
    // One thread for all connections: this program never needs more than one processor.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(THREADS)
        .build()?;
    let port = Arc::new(Port::new(shelf, tls, args.kib_per_second)?);
    runtime.block_on(async {
        let listener = TcpListener::from_std(listener)?;
        log::line(&serde_json::json!({ "event": "start", "address": address.to_string() }));
        if args.app {
            line(format_args!("{}", serde_json::json!({ "address": address.to_string() })))?;
        }
        tokio::select! {
            () = port.run(listener) => {}
            () = input_end(), if args.app => {}
        }
        Ok(())
    })
}

pub struct Port {
    shelf: Shelf,
    tls: Option<Tls>,
    places: Arc<Semaphore>,
    networks: Mutex<HashMap<IpAddr, usize>>,
    bytes_per_second: f64,
    /// The time when the traffic of all earlier answers is over.
    is_free: Mutex<Instant>,
    /// The answer to all that is not there.
    nothing: Bytes,
}

/// The place of one connection. It is free again at its end.
struct Place {
    port: Arc<Port>,
    network: IpAddr,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.port.networks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = all.get_mut(&self.network) {
            *count -= 1;
            if *count == 0 {
                all.remove(&self.network);
            }
        }
    }
}

impl Port {
    pub fn new(shelf: Shelf, tls: Option<Tls>, kib_per_second: u32) -> Result<Self> {
        Ok(Self {
            shelf,
            tls,
            places: Arc::new(Semaphore::new(MOST)),
            networks: Mutex::default(),
            bytes_per_second: f64::from(kib_per_second) * 1024.0,
            is_free: Mutex::new(Instant::now()),
            nothing: empty_live_page(EMPTY_MINUTES)?.into(),
        })
    }

    /// Answers readers. All connections end together with this future.
    pub async fn run(self: &Arc<Self>, listener: TcpListener) {
        let mut connections = JoinSet::new();
        let mut look = tokio::time::interval(LOOK_AGAIN);
        loop {
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                Some(_) = connections.join_next() => continue,
                _ = look.tick() => {
                    if let Some(tls) = &self.tls {
                        tls.refresh();
                    }
                    continue;
                }
            };
            let Ok((stream, from)) = accepted else {
                // Usually there are too many open files. Some connections must end first.
                tokio::time::sleep(ROOM_TIME).await;
                continue;
            };
            let Some(place) = self.enter(from.ip()) else { continue };
            let own = Arc::clone(self);
            connections.spawn(async move {
                let _place = place;
                let work = async {
                    let stream = Stream(stream);
                    match own.tls.as_ref().map(Tls::acceptor) {
                        None => own.connection(stream).await,
                        Some(acceptor) => {
                            if let Ok(stream) = acceptor.accept(stream).await {
                                own.connection(stream).await;
                            }
                        }
                    }
                };
                let _ = tokio::time::timeout(TIME, work).await;
            });
        }
    }

    /// Gives a place, or `None` when there is none for this network. A proxy on this computer brings
    /// the readers of all networks.
    fn enter(self: &Arc<Self>, from: IpAddr) -> Option<Place> {
        let permit = Arc::clone(&self.places).try_acquire_owned().ok()?;
        let network = network(from);
        let mut all = self.networks.lock().unwrap_or_else(PoisonError::into_inner);
        let count = all.entry(network).or_default();
        if *count >= MOST_OF_ONE && !from.to_canonical().is_loopback() {
            return None;
        }
        *count += 1;
        Some(Place { port: Arc::clone(self), network, _permit: permit })
    }

    /// One request, and then the end. An error is a client that went away or that sent no HTTP.
    async fn connection<T: AsyncRead + AsyncWrite + Unpin>(self: &Arc<Self>, stream: T) {
        let service =
            service_fn(|request| async { Ok::<_, Infallible>(self.answer(request).await) });
        let _ = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(HEAD_TIME)
            .max_header_size(MOST_HEAD)
            .max_buf_size(2 * MOST_HEAD)
            .keep_alive(false)
            .serve_connection(TokioIo::new(stream), service)
            .await;
    }

    /// Never reads the body of a request.
    async fn answer<B>(self: &Arc<Self>, request: Request<B>) -> Response<Body> {
        let is_read = matches!(*request.method(), Method::GET | Method::HEAD);
        let path = request.uri().path();
        if !is_read || request.uri().query().is_some() {
            return self.nothing();
        }
        if path == "/healthz" {
            return if self.shelf.is_alive() { healthy() } else { self.nothing() };
        }
        let Some(id) = path.strip_prefix('/').and_then(Id::read) else { return self.nothing() };
        let own = Arc::clone(self);
        let read = move || {
            ensure!(own.shelf.is_alive(), "the database server gives no sign");
            own.shelf.read(&id)
        };
        // The reason can help an attacker, and the owner sees the state of a view in the app.
        match tokio::task::spawn_blocking(read).await {
            Ok(Ok((label, page))) => {
                if !self.wait_for_traffic(page.len()).await {
                    return busy();
                }
                shown(&label, page).unwrap_or_else(|| self.nothing())
            }
            _ => self.nothing(),
        }
    }

    /// Waits until the earlier answers had their time. Returns `false` when too many are before this one.
    async fn wait_for_traffic(&self, bytes: usize) -> bool {
        let now = Instant::now();
        let start = {
            let mut free = self.is_free.lock().unwrap_or_else(PoisonError::into_inner);
            let start = now.max(*free);
            if start - now > TRAFFIC_TIME {
                return false;
            }
            *free = start + Duration::from_secs_f64(bytes as f64 / self.bytes_per_second);
            start
        };
        tokio::time::sleep_until(start.into()).await;
        true
    }

    fn nothing(&self) -> Response<Body> {
        // It says nothing, so each website can show it in place of a page.
        page(StatusCode::NOT_FOUND, "*", self.nothing.clone())
            .unwrap_or_else(|| Response::new(Body::default()))
    }
}

fn healthy() -> Response<Body> {
    Response::new(Body::from("ok\n"))
}

fn busy() -> Response<Body> {
    let mut response = Response::new(Body::from("busy, try again\n"));
    *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
    response
}

fn shown(label: &Label, text: Vec<u8>) -> Option<Response<Body>> {
    page(StatusCode::OK, label.website.as_deref().unwrap_or("'none'"), text.into())
}

/// The rules stop scripts and forms also when somebody exchanged a page. `sandbox` needs the word for
/// scripts, or the page cannot load itself again.
fn page(status: StatusCode, websites: &str, text: Bytes) -> Option<Response<Body>> {
    let policy = format!(
        "{}; base-uri 'none'; form-action 'none'; frame-ancestors {websites}; sandbox allow-scripts",
        page_policy()
    );
    let mut response = Response::new(Body::from(text));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    let fixed: [(HeaderName, &'static str); 6] = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
        (HeaderName::from_static("x-robots-tag"), "noindex, nofollow"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&policy).ok()?);
    Some(response)
}
