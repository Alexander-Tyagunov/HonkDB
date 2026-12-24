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

    /// The first message of a client that knows at most this version, such as `[3, 2]` for TLS 1.1.
    /// `listed` are the versions in the newer list, which TLS 1.3 brought.
    fn hello(version: [u8; 2], listed: &[[u8; 2]]) -> Vec<u8> {
        let mut extensions = Vec::new();
        let mut add = |kind: u8, data: &[u8]| {
            extensions.extend([0, kind, 0, data.len() as u8]);
            extensions.extend(data);
        };
        // The curve P-256, plain points, and signatures with P-256, P-384 and Ed25519.
        add(10, &[0, 2, 0, 23]);
        add(11, &[1, 0]);
        add(13, &[0, 6, 4, 3, 5, 3, 8, 7]);
        if !listed.is_empty() {
            add(43, &[&[2 * listed.len() as u8], listed.concat().as_slice()].concat());
        }
        let mut body = version.to_vec();
        body.extend([7; 32]);
        // No session, two methods (ECDHE with ECDSA: AES-128-GCM and AES-128-CBC), no compression.
        body.extend([0, 0, 4, 0xc0, 0x2b, 0xc0, 0x09, 1, 0, 0, extensions.len() as u8]);
        body.extend(extensions);
        let message = [&[1, 0, 0, body.len() as u8], body.as_slice()].concat();
        [&[22, 3, 1, 0, message.len() as u8], message.as_slice()].concat()
    }

    #[test]
    fn a_client_with_an_old_version_of_tls_gets_nothing() {
        let dir = std::env::temp_dir().join(format!("lobster-tls-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("cert.pem"), dir.join("key.pem")];
        let made = rcgen::generate_simple_self_signed(["db.example".to_owned()]).unwrap();
        std::fs::write(&files[0], made.cert.pem()).unwrap();
        std::fs::write(&files[1], made.signing_key.serialize_pem()).unwrap();
        let config = config(&files[0], &files[1]).unwrap().0;
        let answer = |hello: Vec<u8>| {
            let mut server = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
            server.read_tls(&mut hello.as_slice()).unwrap();
            let is_good = server.process_new_packets().is_ok();
            let mut out = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut out).unwrap();
            }
            (is_good, out)
        };
        // The same message with TLS 1.2 works, so only the version makes the difference.
        for listed in [&[][..], &[[3, 3]]] {
            let (is_good, out) = answer(hello([3, 3], listed));
            assert!(is_good && out[0] == 22, "{listed:?} {out:?}");
        }
        let old: [([u8; 2], &[[u8; 2]]); 5] = [
            ([3, 0], &[]),
            ([3, 1], &[]),
            ([3, 2], &[]),
            ([3, 3], &[[3, 2]]),
            ([3, 3], &[[3, 2], [3, 1], [3, 0]]),
        ];
        for (version, listed) in old {
            let (is_good, out) = answer(hello(version, listed));
            // One alert, and nothing of the certificate: a fatal error (2), the version (70).
            assert!(!is_good, "{version:?} {listed:?}");
            assert!(out[0] == 21 && out.ends_with(&[2, 70]), "{version:?} {listed:?} {out:?}");
            assert_eq!(out.len(), 7);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
