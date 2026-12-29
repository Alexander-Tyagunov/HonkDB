//! Makes sure that the program at the other end is the real `honk serve`, before it gets a token.
//!
//! Another account of this computer can take a port or replace a file in a shared directory. There
//! are two ways to notice this, and no way without a check:
//!
//! - A Unix socket. The kernel says which user runs the program at the other end. It must be the
//!   user of this program.
//! - TLS with one exact certificate. A certificate is public, so the server also proves with its
//!   signature in the handshake that it has the private key.
//!
//! With `ssh://HOST`, the socket is the one of our own `ssh`, and the server is on another computer. `ssh`
//! proves that computer. Only a certificate also proves the server on it.
//!
//! On Windows, the socket is a port where both ends prove that they know a secret of this user, and the
//! connection of `ssh` is a pipe to it.
//!
//! The desktop app also reaches a server directly over a network, always with TLS, see
//! [`crate::remote::reach`].
//!
//! A command at the terminal can also use a port of this computer without TLS, as other clients of the
//! server do. Nothing proves that program then, and the command says so. `honk web` never does this.
//!
//! A program of the same user passes the first check. It can also read the database file.

use std::fmt;
use std::fs;
use std::io::Read;
use std::net::Ipv4Addr;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[cfg(unix)]
use anyhow::bail;
use anyhow::{Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::version::TLS13;
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

#[cfg(any(windows, test))]
use crate::remote::pipe::Way;
/// The name that `honk serve` gives its socket.
pub use crate::serve::socket::HOST as SOCKET;
/// The `Host` that the server accepts at a port.
pub const LOCAL: &str = "127.0.0.1";
const CONNECT_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// The way to another computer can be slow, and a name can have several addresses.
pub const FAR_TIME: Duration = Duration::from_secs(20);
/// The time between the file of a socket and the first connection that it takes.
#[cfg(unix)]
const LISTEN_TIME: Duration = Duration::from_secs(2);
/// The most bytes of a path that each system permits for a socket.
#[cfg(unix)]
const MOST_PATH: usize = 103;
const MOST_CERT: u64 = 64 << 10;

pub trait Link: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Link for T {}

/// A connection to a server that passed the check.
pub type Stream = Box<dyn Link>;

#[derive(Clone)]
pub enum Server {
    Socket {
        dir: PathBuf,
        #[cfg(unix)]
        user: u32,
    },
    /// The socket of `ssh`, which leads to a port of `127.0.0.1` on another computer.
    #[cfg(unix)]
    Tunnel {
        dir: PathBuf,
        user: u32,
        /// With `--server-cert`. There is no way back to a connection without TLS.
        connector: Option<TlsConnector>,
    },
    /// The same without a socket. It has the certificate too.
    #[cfg(any(windows, test))]
    Piped(Arc<Way>),
    Pinned {
        address: SocketAddr,
        connector: TlsConnector,
    },
    /// A server that the desktop app reaches directly. It always has TLS.
    Far {
        host: String,
        port: u16,
        connector: TlsConnector,
        /// The `Host` of the requests.
        name: String,
    },
    /// A port of this computer without a proof, only for [`crate::remote`].
    Here {
        port: u16,
    },
}

impl Server {
    #[cfg(unix)]
    pub fn socket(dir: PathBuf) -> Result<Self> {
        if std::os::unix::ffi::OsStrExt::as_bytes(dir.join(SOCKET).as_os_str()).len() > MOST_PATH {
            bail!(
                "the path of the socket is longer than {MOST_PATH} bytes: use a shorter directory"
            );
        }
        Ok(Self::Socket { dir, user: rustix::process::geteuid().as_raw() })
    }

    #[cfg(windows)]
    pub fn socket(dir: PathBuf) -> Result<Self> {
        Ok(Self::Socket { dir })
    }

    /// On Windows, each connection has a `ssh` of its own.
    #[cfg(any(windows, test))]
    pub fn piped(way: Arc<Way>) -> Self {
        Self::Piped(way)
    }

    /// `dir` is the folder with the socket of `ssh`.
    #[cfg(unix)]
    pub fn tunnel(dir: PathBuf, connector: Option<TlsConnector>) -> Self {
        Self::Tunnel { dir, user: rustix::process::geteuid().as_raw(), connector }
    }

    pub fn pinned(address: SocketAddr, file: &Path) -> Result<Self> {
        Ok(Self::Pinned { address, connector: pinned(certificate(file)?)? })
    }

    /// A port of `127.0.0.1`. Without a certificate, the connection has no TLS.
    pub fn here(port: u16, cert: Option<CertificateDer<'static>>) -> Result<Self> {
        match cert {
            Some(cert) => {
                let address = (Ipv4Addr::LOCALHOST, port).into();
                Ok(Self::Pinned { address, connector: pinned(cert)? })
            }
            None => Ok(Self::Here { port }),
        }
    }

    /// The only `Host` that the server accepts here.
    pub fn host(&self) -> &str {
        match self {
            Self::Socket { .. } => SOCKET,
            #[cfg(unix)]
            Self::Tunnel { .. } => LOCAL,
            #[cfg(any(windows, test))]
            Self::Piped(_) => LOCAL,
            Self::Far { name, .. } => name,
            Self::Here { .. } => LOCAL,
            Self::Pinned { .. } => LOCAL,
        }
    }

    /// The time for [`Self::connect`].
    pub fn patience(&self) -> Duration {
        match self {
            #[cfg(any(windows, test))]
            Self::Piped(way) => way.patience(),
            Self::Far { .. } => FAR_TIME,
            _ => CONNECT_TIME,
        }
    }

    /// Connects and checks who answers. It sends no data of a person.
    pub async fn connect(&self) -> Result<Stream> {
        match self {
            #[cfg(windows)]
            Self::Socket { dir } => Ok(Box::new(crate::serve::socket::connect(dir).await?)),
            #[cfg(unix)]
            Self::Socket { dir, user } => Ok(Box::new(connect_own(dir, *user).await?)),
            #[cfg(any(windows, test))]
            Self::Piped(way) => way.connect().await,
            #[cfg(unix)]
            Self::Tunnel { dir, user, connector } => {
                let stream = connect_new(dir, *user).await?;
                match connector {
                    Some(connector) => secure(connector, Ipv4Addr::LOCALHOST.into(), stream).await,
                    None => Ok(Box::new(stream)),
                }
            }
            Self::Here { port } => {
                let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, *port)).await?;
                stream.set_nodelay(true)?;
                Ok(Box::new(stream))
            }
            Self::Far { host, port, connector, .. } => {
                let stream = TcpStream::connect((host.as_str(), *port)).await;
                let stream = stream.with_context(|| format!("cannot reach {host}, port {port}"))?;
                stream.set_nodelay(true)?;
                let name = ServerName::try_from(host.clone())?;
                Ok(Box::new(connector.connect(name, stream).await?))
            }
            Self::Pinned { address, connector } => {
                let stream = TcpStream::connect(address).await?;
                stream.set_nodelay(true)?;
                secure(connector, address.ip(), stream).await
            }
        }
    }
}

/// Connects to a socket in a folder that only this user can open.
#[cfg(unix)]
async fn connect_own(dir: &Path, user: u32) -> Result<tokio::net::UnixStream> {
    // This gives a clear error early. Only the check after it is a proof.
    check_owner(dir, &fs::symlink_metadata(dir)?, &[user], 0o077)?;
    let stream = tokio::net::UnixStream::connect(dir.join(SOCKET)).await?;
    check_peer(&stream, user)?;
    Ok(stream)
}

/// The same for the socket of `ssh`. Its file is there a moment before `ssh` listens, and the system refuses a
/// connection in between. So this tries again, for a short time only: a socket that `ssh` left behind refuses too.
#[cfg(unix)]
async fn connect_new(dir: &Path, user: u32) -> Result<tokio::net::UnixStream> {
    let start = tokio::time::Instant::now();
    loop {
        let error = match connect_own(dir, user).await {
            Ok(stream) => return Ok(stream),
            Err(error) => error,
        };
        let is_refused = error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::ConnectionRefused);
        if !is_refused || start.elapsed() > LISTEN_TIME {
            return Err(error);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Checks the certificate of the server at the other end.
async fn secure(to: &TlsConnector, address: IpAddr, stream: impl Link + 'static) -> Result<Stream> {
    let stream = to.connect(ServerName::IpAddress(address.into()), stream).await;
    Ok(Box::new(stream.context("the server is not the one of --server-cert, or of the key ring")?))
}

/// The same at the other end of `ssh`.
#[cfg(any(windows, test))]
pub async fn secure_here(to: &TlsConnector, stream: impl Link + 'static) -> Result<Stream> {
    secure(to, Ipv4Addr::LOCALHOST.into(), stream).await
}

/// Reads the certificate of a server from a PEM file. In a chain, it is the first one.
pub fn certificate(file: &Path) -> Result<CertificateDer<'static>> {
    CertificateDer::from_pem_slice(&read_pin(file)?)
        .with_context(|| format!("{} has no certificate", file.display()))
}

/// The certificate stays the same until the next start, so a changed file is never used by itself.
pub fn pinned(cert: CertificateDer<'static>) -> Result<TlsConnector> {
    connector(Box::new(move |other, _, _| *other == cert))
}

/// Decides about a certificate, with the others of its chain and the time of now.
pub type Rule = dyn Fn(&CertificateDer<'_>, &[CertificateDer<'_>], UnixTime) -> bool + Send + Sync;

/// A connection counts only with a certificate that the rule accepts, and when the server has its key.
pub fn connector(rule: Box<Rule>) -> Result<TlsConnector> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Checked { rule, provider }))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config).into())
}

/// Asks the system who runs the program at the other end.
#[cfg(unix)]
pub fn check_peer(stream: &tokio::net::UnixStream, user: u32) -> Result<()> {
    let peer = stream.peer_cred().context("the system does not say who answers")?;
    if peer.uid() != user {
        bail!("another user, {}, answers at the socket", peer.uid());
    }
    Ok(())
}

/// Reads the certificate. A person who can change the file could give the place of the server to
/// another program.
fn read_pin(file: &Path) -> Result<Vec<u8>> {
    let cannot = || format!("cannot read {}", file.display());
    let opened = fs::File::open(file).with_context(cannot)?;
    #[cfg(unix)]
    {
        let path = fs::canonicalize(file).with_context(cannot)?;
        let users = [rustix::process::geteuid().as_raw(), 0];
        let dir = path.parent().context("the certificate has no directory")?;
        check_owner(dir, &fs::metadata(dir)?, &users, 0o022)?;
        let data = opened.metadata()?;
        if !data.is_file() {
            bail!("{} is not a file", file.display());
        }
        check_rights(file, &data, &users, 0o022)?;
    }
    let mut pem = Vec::new();
    opened.take(MOST_CERT).read_to_end(&mut pem).with_context(cannot)?;
    Ok(pem)
}

/// Checks a directory. `data` must come from a function that does not follow a link, when a link is
/// not permitted.
#[cfg(unix)]
pub fn check_owner(dir: &Path, data: &fs::Metadata, users: &[u32], others: u32) -> Result<()> {
    if !data.is_dir() {
        bail!("{} is not a directory", dir.display());
    }
    check_rights(dir, data, users, others)
}

/// `others` has the rights that no other user can have.
#[cfg(unix)]
fn check_rights(path: &Path, data: &fs::Metadata, users: &[u32], others: u32) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    if !users.contains(&data.uid()) {
        bail!("{} belongs to another user", path.display());
    }
    if data.mode() & others != 0 {
        let right = if others == 0o022 { "go-w" } else { "go-rwx" };
        bail!("other users have rights for {0}. Run: chmod {right} {0}", path.display());
    }
    Ok(())
}

struct Checked {
    rule: Box<Rule>,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Checked")
    }
}

impl ServerCertVerifier for Checked {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if (self.rule)(cert, chain, now) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    // The configuration has only TLS 1.3, but the library needs this function.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, signed, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, signed, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    /// `ssh` makes the file of its socket, and listens a moment later. A socket that nobody has any more is the same
    /// for the one who connects.
    #[tokio::test]
    async fn a_socket_can_listen_a_moment_after_its_file_is_there() {
        let dir = std::env::temp_dir().join(format!("honk-listen-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let user = fs::metadata(&dir).unwrap().uid();
        let path = dir.join(SOCKET);
        let listen = || std::os::unix::net::UnixListener::bind(&path).unwrap();

        drop(listen());
        let refused = connect_own(&dir, user).await.unwrap_err();
        let refused = refused.downcast_ref::<std::io::Error>().map(std::io::Error::kind);
        assert_eq!(refused, Some(std::io::ErrorKind::ConnectionRefused));
        let late = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            fs::remove_file(&path).unwrap();
            // Both calls are in this function, so no try comes between them.
            listen()
        };
        let (stream, listener) = tokio::join!(connect_new(&dir, user), late);
        assert!(stream.is_ok(), "{:?}", stream.err());

        // A socket that stays dead is an error, and not a wait for ever.
        drop(listener);
        let start = tokio::time::Instant::now();
        assert!(connect_new(&dir, user).await.is_err());
        assert!(start.elapsed() < LISTEN_TIME * 3);
        fs::remove_dir_all(&dir).unwrap();
    }
}
