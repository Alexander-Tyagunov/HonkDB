//! False database servers. None of them can get a byte of a request.

#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::sync::Mutex;

use rcgen::{CertifiedKey, KeyPair, generate_simple_self_signed};
use rustls::ServerConfig;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::TlsAcceptor;
use zeroize::Zeroizing;

use super::*;
#[cfg(unix)]
use crate::web::identity::check_peer;
use crate::web::secret::ServerToken;
use crate::web::upstream::Call;

const TOKEN: &str = "hnk_marker";

async fn send(server: Server) -> Result<u16, String> {
    let token = ServerToken::new(Zeroizing::new(TOKEN.into())).unwrap();
    let upstream = Upstream::new(server);
    let memory = Memory::new(256 << 20);
    let answer = upstream.send(Call::Info, &token, b"", memory.room(0), &|| true).await;
    answer.map(|answer| answer.unwrap().status.as_u16()).map_err(|error| format!("{error:#}"))
}

/// Accepts connections, and saves all that it gets.
#[cfg(unix)]
fn record(listener: UnixListener) -> Arc<Mutex<Vec<u8>>> {
    let got = Arc::new(Mutex::new(Vec::new()));
    let all = Arc::clone(&got);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut bytes = vec![0; 4096];
            while let Ok(n @ 1..) = stream.read(&mut bytes).await {
                all.lock().unwrap().extend_from_slice(&bytes[..n]);
                let answer = "HTTP/1.1 403 F\r\ncontent-length: 0\r\n\r\n";
                let _ = stream.write_all(with_check(answer, &bytes[..n]).as_bytes()).await;
            }
        }
    });
    got
}

/// WEB-19, SRV-24
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_of_another_user_gets_nothing() {
    let dir = new_dir();
    let run = dir.join("run");
    let got = record(listen(&run));
    let user = rustix::process::geteuid().as_raw();
    assert_eq!(send(Server::Socket { dir: run.clone(), user }).await, Ok(403));
    assert!(String::from_utf8_lossy(&got.lock().unwrap()).contains(TOKEN));
    got.lock().unwrap().clear();

    // The directory looks correct for the expected user only in its mode.
    let error = send(Server::Socket { dir: run.clone(), user: user + 1 }).await.unwrap_err();
    assert!(error.contains("belongs to another user"), "{error}");
    for mode in [0o710, 0o701, 0o770, 0o755, 0o777] {
        fs::set_permissions(&run, fs::Permissions::from_mode(mode)).unwrap();
        let error = send(Server::socket(run.clone()).unwrap()).await.unwrap_err();
        assert!(error.contains("chmod go-rwx"), "{error}");
    }
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&run, dir.join("link")).unwrap();
    let error = send(Server::socket(dir.join("link")).unwrap()).await.unwrap_err();
    assert!(error.contains("is not a directory"), "{error}");
    assert!(got.lock().unwrap().is_empty());

    // The server is gone, or its place has another file.
    let old = dir.join("old");
    drop(listen(&old));
    assert!(send(Server::socket(old.clone()).unwrap()).await.is_err());
    fs::remove_file(old.join(SOCKET)).unwrap();
    assert!(send(Server::socket(old.clone()).unwrap()).await.is_err());
    fs::write(old.join(SOCKET), "text").unwrap();
    assert!(send(Server::socket(old.clone()).unwrap()).await.is_err());
    assert_eq!(fs::read_to_string(old.join(SOCKET)).unwrap(), "text");
    let long = Server::socket(dir.join("x".repeat(100))).err().unwrap().to_string();
    assert!(long.contains("shorter directory"), "{long}");
}

/// WEB-19, SRV-24: the directory is correct, and only the kernel knows about the other user.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_user_at_the_other_end_decides() {
    let dir = new_dir();
    let got = record(listen(&dir.join("run")));
    let stream = UnixStream::connect(dir.join("run").join(SOCKET)).await.unwrap();
    let user = rustix::process::geteuid().as_raw();
    assert!(check_peer(&stream, user).is_ok());
    let error = check_peer(&stream, user + 1).unwrap_err().to_string();
    assert!(error.contains("another user"), "{error}");
    assert!(got.lock().unwrap().is_empty());
}

/// Starts a TLS server that answers with this text. Returns its address and what it gets.
async fn tls(
    cert: &CertifiedKey<KeyPair>,
    pair: &KeyPair,
    text: String,
) -> (std::net::SocketAddr, Arc<Mutex<Vec<u8>>>) {
    use rustls::sign::CertifiedKey as Signer;
    #[derive(Debug)]
    struct Always(Arc<Signer>);
    impl rustls::server::ResolvesServerCert for Always {
        fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<Signer>> {
            Some(Arc::clone(&self.0))
        }
    }
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pair.serialize_der()));
    let signer = provider.key_provider.load_private_key(private).unwrap();
    // `with_single_cert` would refuse a key that does not fit.
    let signer = Signer::new(vec![cert.cert.der().clone()], signer);
    let config = ServerConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Always(Arc::new(signer))));
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let got = Arc::new(Mutex::new(Vec::new()));
    let all = Arc::clone(&got);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let Ok(mut stream) = acceptor.accept(stream).await else { continue };
            let mut bytes = vec![0; 4096];
            if let Ok(n) = stream.read(&mut bytes).await {
                all.lock().unwrap().extend_from_slice(&bytes[..n]);
                let _ = stream.write_all(with_check(&text, &bytes[..n]).as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        }
    });
    (address, got)
}

/// WEB-19, SRV-24
#[tokio::test(flavor = "multi_thread")]
async fn only_the_server_with_the_certificate_and_its_key_gets_a_token() {
    let dir = new_dir();
    let new = || generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let (ours, other) = (new(), new());
    let pin = dir.join("server-cert");
    fs::write(&pin, ours.cert.pem()).unwrap();
    fs::set_permissions(&pin, fs::Permissions::from_mode(0o600)).unwrap();
    let good = "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n".to_owned();

    let (address, got) = tls(&ours, &ours.signing_key, good.clone()).await;
    assert_eq!(send(Server::pinned(address, &pin).unwrap()).await, Ok(403));
    assert!(String::from_utf8_lossy(&got.lock().unwrap()).contains(TOKEN));

    // Another certificate, and our public certificate with another private key.
    for cert in [&other, &ours] {
        let (address, got) = tls(cert, &other.signing_key, good.clone()).await;
        let error = send(Server::pinned(address, &pin).unwrap()).await.unwrap_err();
        assert!(error.contains("not the one of --server-cert"), "{error}");
        assert!(got.lock().unwrap().is_empty());
        assert!(!error.contains(TOKEN));
    }
    // A program without TLS gets the start of a handshake, and no token.
    let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = plain.local_addr().unwrap();
    let got = tokio::spawn(async move {
        let (mut stream, _) = plain.accept().await.unwrap();
        let mut bytes = Vec::new();
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        let _ = stream.read_to_end(&mut bytes).await;
        bytes
    });
    assert!(send(Server::pinned(address, &pin).unwrap()).await.is_err());
    assert!(!String::from_utf8_lossy(&got.await.unwrap()).contains(TOKEN));

    // A redirect goes nowhere.
    let (second, asked) = tls(&ours, &ours.signing_key, good).await;
    let away =
        format!("HTTP/1.1 307 T\r\nlocation: https://{second}/\r\ncontent-length: 0\r\n\r\n");
    let (first, _) = tls(&ours, &ours.signing_key, away).await;
    assert!(send(Server::pinned(first, &pin).unwrap()).await.is_err());
    assert!(asked.lock().unwrap().is_empty());

    // Who can change the certificate can take the place of the server.
    #[cfg(unix)]
    {
        fs::set_permissions(&pin, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(Server::pinned(first, &pin).is_err());
        fs::set_permissions(&pin, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(Server::pinned(first, &pin).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(Server::pinned(first, &dir).is_err());
    fs::write(&pin, "nothing").unwrap();
    assert!(Server::pinned(first, &pin).is_err());
}

/// WEB-01
#[test]
fn only_this_computer_can_connect() {
    let check = |address: &str| crate::web::check_listen(address.parse().unwrap());
    assert!(check("127.0.0.1:7700").is_ok());
    assert!(check("[::1]:7700").is_ok());
    assert!(check("127.0.0.2:7700").is_err());
    for address in ["0.0.0.0:7700", "[::]:7700", "192.0.2.1:443", "[::ffff:192.0.2.1]:1"] {
        let error = check(address).unwrap_err().to_string();
        assert!(error.contains("SRV-24") && error.contains("sandbox"), "{address}");
    }
}
