//! TLS 1.2 and 1.3 with a certificate from two PEM files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use rustls::ServerConfig;
use rustls::client::verify_server_name;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::ParsedCertificate;
use rustls::version::{TLS12, TLS13};
use tokio_rustls::TlsAcceptor;

use crate::log;

/// The time and the size of the two files.
type Stamp = [Option<(SystemTime, u64)>; 2];

pub struct Tls {
    cert: PathBuf,
    key: PathBuf,
    current: Mutex<Current>,
}

struct Current {
    config: Arc<ServerConfig>,
    /// The certificate of the server itself, without the others of the chain.
    own: CertificateDer<'static>,
    stamp: Stamp,
}

impl Tls {
    pub fn load(cert: &Path, key: &Path) -> Result<Self> {
        warn_if_open(key);
        let stamp = stamp(cert, key);
        let (config, own) = config(cert, key)?;
        let current = Mutex::new(Current { config, own, stamp });
        Ok(Self { cert: cert.into(), key: key.into(), current })
    }

    pub fn acceptor(&self) -> TlsAcceptor {
        Arc::clone(&self.lock().config).into()
    }

    /// Returns `true` when the certificate is for exactly this name or address. A name that only fits
    /// `*.example.com` can belong to another program.
    pub fn has_name(&self, name: &str) -> bool {
        let Ok(server) = ServerName::try_from(name) else { return false };
        let own = self.lock().own.clone();
        let is_for = |own| verify_server_name(&own, &server).is_ok();
        let is_whole = matches!(server, ServerName::IpAddress(_)) || has_dns_name(&own, name);
        is_whole && ParsedCertificate::try_from(&own).is_ok_and(is_for)
    }

    /// Uses the certificate that is in the files now, because free certificates change every few
    /// weeks. When the new one has an error, the server continues with the old one.
    pub fn refresh(&self) {
        let stamp = stamp(&self.cert, &self.key);
        if stamp == self.lock().stamp {
            return;
        }
        match config(&self.cert, &self.key) {
            Ok((config, own)) => {
                warn_if_open(&self.key);
                *self.lock() = Current { config, own, stamp };
                log::line(&serde_json::json!({ "event": "new certificate" }));
            }
            // The next look tries again: one of the two files can be old.
            Err(error) => log::error(&format!("{error:#}")),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Looks for the name as a certificate writes it: the tag 2, the length and the text. The library
/// checks the certificate, but does not tell if a name fits only a `*`.
fn has_dns_name(certificate: &[u8], name: &str) -> bool {
    let Ok(length) = u8::try_from(name.len()) else { return false };
    let head = if length < 128 { vec![0x82, length] } else { vec![0x82, 0x81, length] };
    certificate.windows(head.len() + name.len()).any(|part| {
        let (start, text) = part.split_at(head.len());
        start == head && text.eq_ignore_ascii_case(name.as_bytes())
    })
}

/// Everyone who can read the key can answer in the name of this server.
#[cfg(unix)]
fn warn_if_open(key: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(file) = key.metadata() else { return };
    if file.permissions().mode() & 0o077 != 0 {
        let path = key.display();
        log::line(&serde_json::json!({
            "event": "warning",
            "message": format!("other users can read {path}: chmod 600 {path}"),
        }));
    }
}

#[cfg(not(unix))]
fn warn_if_open(_: &Path) {}

fn stamp(cert: &Path, key: &Path) -> Stamp {
    [cert, key].map(|path| path.metadata().and_then(|m| Ok((m.modified()?, m.len()))).ok())
}

fn config(cert: &Path, key: &Path) -> Result<(Arc<ServerConfig>, CertificateDer<'static>)> {
    let cannot = |path: &Path| format!("cannot read {}", path.display());
    let chain: Vec<_> = CertificateDer::pem_file_iter(cert)
        .and_then(Iterator::collect)
        .with_context(|| cannot(cert))?;
    let Some(own) = chain.first().cloned() else {
        bail!("{} has no certificate", cert.display());
    };
    let private = PrivateKeyDer::from_pem_file(key).with_context(|| cannot(key))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13, &TLS12])?
        .with_no_client_auth()
        .with_single_cert(chain, private)
        .context("the certificate and the key do not fit")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((Arc::new(config), own))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn only_a_whole_name_of_the_certificate_is_a_name_of_the_server() {
        let dir = std::env::temp_dir().join(format!("lobster-tls-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("cert.pem"), dir.join("key.pem")];
        let long = format!("{}.{}.example", "a".repeat(63), "b".repeat(63));
        let names = ["DB.example", "*.shop.example", "api.shop.example", &long, "192.0.2.7"];
        let made = rcgen::generate_simple_self_signed(names.map(String::from)).unwrap();
        std::fs::write(&files[0], made.cert.pem()).unwrap();
        std::fs::write(&files[1], made.signing_key.serialize_pem()).unwrap();
        let tls = Tls::load(&files[0], &files[1]).unwrap();
        // The second one is in the certificate, and also fits the star.
        for name in ["db.example", "api.shop.example", &long, "192.0.2.7"] {
            assert!(tls.has_name(name), "{name}");
        }
        let others = ["www.shop.example", "*.shop.example", "shop.example", "b.example", "example"];
        for name in others.into_iter().chain(["", "192.0.2.8", "rcgen self signed cert"]) {
            assert!(!tls.has_name(name), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
