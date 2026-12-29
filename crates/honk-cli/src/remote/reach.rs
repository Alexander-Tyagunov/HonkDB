//! How the desktop app finds a server with only its address: directly, or through `ssh`.
//!
//! A person does not have to know if the server has TLS, or to copy its certificate. The first connection finds it
//! out, before the token goes out:
//!
//! | The certificate | Over a network | At the computer of `ssh`, or at this one |
//! | --- | --- | --- |
//! | the one from before | good | good |
//! | of a public authority, for this name | good | good |
//! | a new one, for the first time | the person decides | good for `ssh`, which proved the computer |
//! | another one than before | the person decides | the person decides |
//! | none | never | good, when there was none before |
//!
//! After the first good answer, the connection takes only this certificate until its end.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Error, Result, bail, ensure};
use rustls::RootCertStore;
use rustls::client::{verify_server_cert_signed_by_trust_anchor, verify_server_name};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use serde::Serialize;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use zeroize::Zeroizing;

use super::asks::{self, Answers, Asks};
use super::host::Host;
use super::options::Route;
use super::tunnel::{Questions, Tunnel};
use crate::token;
use crate::web::identity::{self, LOCAL, Server, connector, pinned};

/// Where the server is, and what the person knows about it.
pub struct To {
    pub ssh: Option<Host>,
    /// The name of the server, as this computer sees it, or the one of `ssh`.
    pub host: String,
    pub port: u16,
    /// The private key for `ssh`.
    pub key: Option<PathBuf>,
    /// The program that reaches the computer of `ssh`.
    pub proxy: Option<String>,
    /// The name under which `ssh` remembers the key of its computer.
    pub alias: Option<String>,
    /// `ssh` reads its settings files.
    pub settings: bool,
    /// The file with the certificate of the server.
    pub cert: Option<PathBuf>,
    /// The SHA-256 of the certificate from before.
    pub known: Option<String>,
    /// The fingerprint of the key of a new computer that the person accepted.
    pub trusted: Option<String>,
    /// The proxy proves the computer of `ssh`, so its first key is good.
    pub takes_new: bool,
}

pub struct Reached {
    pub tunnel: Option<Tunnel>,
    pub server: Server,
    /// The SHA-256 of a certificate that no authority proves, for the next time.
    pub known: Option<String>,
    /// On Windows, each connection starts `ssh`, which can ask again.
    pub asks: Option<Asks>,
}

/// What only the person can decide or give.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unknown {
    Server {
        fingerprint: String,
        is_changed: bool,
    },
    Computer {
        fingerprint: String,
        question: String,
    },
    Secret {
        question: String,
        /// The private key that needed a passphrase first.
        key: Option<String>,
    },
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Server { is_changed: false, .. } => {
                f.write_str("this computer does not know the certificate of the server yet")
            }
            Self::Server { .. } => f.write_str("the server has another certificate than before"),
            Self::Computer { .. } => f.write_str("this computer does not know that computer yet"),
            Self::Secret { question, .. } => {
                write!(f, "ssh asked for this, and has no answer: {question}")
            }
        }
    }
}

impl std::error::Error for Unknown {}

/// Decides about the certificate of a connection, see the table above.
struct Learner {
    known: Option<String>,
    /// The name for a public authority. `None` for a server at this computer or at the one of `ssh`.
    name: Option<ServerName<'static>>,
    takes_first: bool,
    roots: RootCertStore,
    found: Mutex<Found>,
}

#[derive(Default)]
struct Found {
    /// The certificate that counts from now on.
    taken: Option<CertificateDer<'static>>,
    is_public: bool,
    refused: Option<String>,
}

impl Learner {
    fn accepts(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> bool {
        // The lock stays until the end, so two connections at the same time cannot take two certificates.
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(taken) = &found.taken {
            return taken == cert;
        }
        let print = token::hash_bytes(cert);
        let is_known = self.known.as_ref() == Some(&print);
        let is_public = !is_known && self.is_public(cert, chain, now);
        if is_known || is_public || self.known.is_none() && self.takes_first {
            found.taken = Some(cert.clone().into_owned());
            found.is_public = is_public;
            return true;
        }
        found.refused = Some(print);
        false
    }

    fn is_public(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> bool {
        let algorithms =
            rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms;
        let (Some(name), Ok(cert)) = (&self.name, ParsedCertificate::try_from(cert)) else {
            return false;
        };
        let roots = &self.roots;
        verify_server_cert_signed_by_trust_anchor(&cert, roots, chain, now, algorithms.all).is_ok()
            && verify_server_name(&cert, name).is_ok()
    }

    /// The error for the person, when this is why there is no connection.
    fn explain(&self, error: Error) -> Error {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        match &found.refused {
            Some(print) => {
                let is_changed = self.known.is_some();
                Unknown::Server { fingerprint: print.clone(), is_changed }.into()
            }
            None if is_end(&error) => error.context(
                "the connection to that computer is there, but nothing answers at the port of the database. Is \
                 honk serve running there, with this port?",
            ),
            None => error,
        }
    }

    /// What the next connection must know.
    fn result(&self) -> Option<String> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found.taken.as_ref().filter(|_| !found.is_public).map(|cert| token::hash_bytes(cert))
    }
}

/// Whether the other side answered, but not with TLS. After no answer at all, a second try would only wait again.
fn is_plain(error: &Error) -> bool {
    error.chain().any(|cause| {
        let cause = cause.downcast_ref::<std::io::Error>().and_then(|error| error.get_ref());
        let cause = cause.and_then(|cause| cause.downcast_ref::<rustls::Error>());
        matches!(cause, Some(rustls::Error::InvalidMessage(_)))
    })
}

/// `ssh` closes the connection when nobody has the port at the other end.
fn is_end(error: &Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::UnexpectedEof)
    })
}

fn is_here(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback())
}

pub fn reach(to: &To, secret: Zeroizing<String>) -> Result<Reached> {
    let is_here = is_here(&to.host);
    let name = (!is_here).then(|| ServerName::try_from(to.host.clone())).transpose();
    let learner = Arc::new(Learner {
        known: to.known.clone(),
        name: name.context("this is not the name of a computer")?,
        takes_first: is_here && to.ssh.is_some(),
        roots: RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() },
        found: Mutex::default(),
    });
    let connector = match &to.cert {
        Some(file) => pinned(identity::certificate(file)?)?,
        None => {
            let learner = Arc::clone(&learner);
            connector(Box::new(move |cert, chain, now| learner.accepts(cert, chain, now)))?
        }
    };
    let can_be_plain = is_here && to.known.is_none() && to.cert.is_none();
    let without = |error: Error| {
        if !is_plain(&error) {
            return Err(learner.explain(error));
        }
        ensure!(to.known.is_none(), "the server had a certificate before, and has none now");
        ensure!(
            can_be_plain,
            "the server at {}, port {} has no encryption, so others in the network could read your token. \
             Connect with SSH, or start honk serve with --tls-cert",
            to.host,
            to.port
        );
        Ok(())
    };
    let mut reached = match &to.ssh {
        Some(host) => through(to, host, connector, secret, &without)?,
        None => direct(to, connector, &without)?,
    };
    reached.known = learner.result();
    if let Server::Far { name, .. } = &mut reached.server
        && (reached.known.is_some() || to.cert.is_some())
    {
        // `honk serve` knows itself always under this name, also when nobody gave it the one of the person.
        LOCAL.clone_into(name);
    }
    Ok(reached)
}

fn direct(
    to: &To,
    connector: TlsConnector,
    without: &dyn Fn(Error) -> Result<()>,
) -> Result<Reached> {
    let is_v6 = to.host.contains(':');
    let name = if is_v6 { format!("[{}]", to.host) } else { to.host.clone() };
    let (host, port) = (to.host.clone(), to.port);
    let mut server = Server::Far { host, port, connector, name };
    if let Err(error) = look(&server) {
        without(error)?;
        server = Server::Here { port };
    }
    Ok(Reached { tunnel: None, server, known: None, asks: None })
}

/// The way with `ssh`, and what answers its questions.
pub fn asked(to: &To, host: &Host, secret: Zeroizing<String>) -> Result<(Asks, Route)> {
    let mut names = if secret.is_empty() { Vec::new() } else { asks::names(host, to.settings)? };
    // `ssh` then has this name in its question for the password.
    names.extend(to.alias.clone());
    #[cfg(windows)]
    if let Some(key) = &to.key {
        super::rights::keep_private(key);
    }
    let has_key = to.key.is_some();
    let asks = Asks::start(Answers {
        secret,
        has_key,
        names,
        trusted: to.trusted.clone(),
        takes_new: to.takes_new,
    })?;
    let route = Route {
        host: host.clone(),
        to: if is_here(&to.host) { LOCAL.into() } else { to.host.clone() },
        port: to.port,
        key: to.key.clone(),
        proxy: to.proxy.clone(),
        alias: to.alias.clone(),
        settings: to.settings,
        asks: Some(asks.folder()),
    };
    Ok((asks, route))
}

fn through(
    to: &To,
    host: &Host,
    connector: TlsConnector,
    secret: Zeroizing<String>,
    without: &dyn Fn(Error) -> Result<()>,
) -> Result<Reached> {
    let (asks, route) = asked(to, host, secret)?;
    // The question tells more than the end of `ssh`.
    let explain = |error: Error| asks.open().map_or(error, Into::into);
    #[cfg(unix)]
    let (tunnel, server) = {
        let tunnel = Tunnel::open(route, Questions::Never).map_err(explain)?;
        let folder = tunnel.folder.to_path_buf();
        let mut server = Server::tunnel(folder.clone(), Some(connector));
        if let Err(error) = look(&server) {
            without(error)?;
            server = Server::tunnel(folder, None);
        }
        (tunnel, server)
    };
    #[cfg(windows)]
    let (tunnel, server) = {
        let first = Tunnel::open(route.clone(), Some(connector), Questions::Never);
        let tunnel = match first.map_err(explain) {
            Ok(tunnel) => tunnel,
            Err(error) => {
                without(error)?;
                Tunnel::open(route, None, Questions::Never).map_err(explain)?
            }
        };
        let server = Server::piped(tunnel.way());
        (tunnel, server)
    };
    Ok(Reached { tunnel: Some(tunnel), server, known: None, asks: Some(asks) })
}

/// Connects one time, and sends nothing of the person.
fn look(server: &Server) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        match timeout(identity::FAR_TIME, server.connect()).await {
            Ok(stream) => stream.map(drop),
            Err(_) => bail!("the server does not answer"),
        }
    })
}
