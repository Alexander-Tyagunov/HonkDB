//! TLS 1.2 and 1.3 with a certificate from two PEM files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::version::{TLS12, TLS13};
use tokio_rustls::TlsAcceptor;

/// Free certificates change every few weeks, and the server must not need a new start.
const LOOK_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 60 });

type Stamp = [Option<SystemTime>; 2];

pub struct Tls {
    cert: PathBuf,
    key: PathBuf,
    current: Mutex<Current>,
}

struct Current {
    config: Arc<ServerConfig>,
    stamp: Stamp,
    looked_at: Instant,
}

impl Tls {
    pub fn load(cert: &Path, key: &Path) -> Result<Self> {
        let stamp = stamp(cert, key);
        let config = config(cert, key)?;
        let current = Mutex::new(Current { config, stamp, looked_at: Instant::now() });
        Ok(Self { cert: cert.into(), key: key.into(), current })
    }

    /// Uses the certificate that is in the files now. When the new one has an error, the server
    /// continues with the old one and says so in the log.
    pub fn acceptor(&self) -> TlsAcceptor {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if current.looked_at.elapsed() > LOOK_AGAIN {
            current.looked_at = Instant::now();
            let stamp = stamp(&self.cert, &self.key);
            if stamp != current.stamp {
                match config(&self.cert, &self.key) {
                    Ok(config) => {
                        (current.config, current.stamp) = (config, stamp);
                        super::log(&serde_json::json!({ "event": "new certificate" }));
                    }
                    // The next look tries again: one of the two files can be old.
                    Err(error) => super::log(&serde_json::json!({
                        "event": "error", "message": format!("{error:#}")
                    })),
                }
            }
        }
        Arc::clone(&current.config).into()
    }
}

fn stamp(cert: &Path, key: &Path) -> Stamp {
    [cert, key].map(|path| path.metadata().and_then(|m| m.modified()).ok())
}

fn config(cert: &Path, key: &Path) -> Result<Arc<ServerConfig>> {
    let cannot = |path: &Path| format!("cannot read {}", path.display());
    let chain: Vec<_> = CertificateDer::pem_file_iter(cert)
        .and_then(Iterator::collect)
        .with_context(|| cannot(cert))?;
    if chain.is_empty() {
        bail!("{} has no certificate", cert.display());
    }
    let private = PrivateKeyDer::from_pem_file(key).with_context(|| cannot(key))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13, &TLS12])?
        .with_no_client_auth()
        .with_single_cert(chain, private)
        .context("the certificate and the key do not fit")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}
