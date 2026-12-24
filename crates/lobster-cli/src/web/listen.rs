//! The connections of a server for browsers on this computer. The web app and the frames use it.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::content::Content;
use super::places::{Place, Places};
use super::ports::Ports;
use crate::log;
use crate::serve::io::Timed;
use crate::serve::tls::Tls;

const HEAD_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const STOP_TIME: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 << 10;

/// What a server does with its requests.
pub trait Service: Send + Sync + 'static {
    fn answer(
        self: Arc<Self>,
        from: IpAddr,
        place: Arc<Place>,
        request: Request<Incoming>,
    ) -> impl Future<Output = Response<Content>> + Send;

    /// Ends all sessions, because a browser can now reach another program at this port.
    fn end_all(&self);
}

/// Answers all requests until `stop`, or until the ports are not safe any more.
pub async fn run<S: Service>(
    mut ports: Ports,
    tls: Option<Arc<Tls>>,
    app: &Arc<S>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let scheme = if tls.is_some() { "https" } else { "http" };
    log::line(&serde_json::json!({
        "event": "start", "address": format!("{scheme}://127.0.0.1:{}", ports.port())
    }));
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
        let (app, acceptor) = (Arc::clone(app), tls.as_ref().map(|tls| tls.acceptor()));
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
    if let Some(error) = failure {
        // A browser can now reach another program at this port, so nothing here can continue.
        app.end_all();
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

async fn connection<S, T>(
    stream: T,
    from: IpAddr,
    app: Arc<S>,
    place: &Arc<Place>,
    mut stops: watch::Receiver<bool>,
) where
    S: Service,
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |request| {
        let (app, place) = (Arc::clone(&app), Arc::clone(place));
        async move { Ok::<_, Infallible>(app.answer(from, place, request).await) }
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
