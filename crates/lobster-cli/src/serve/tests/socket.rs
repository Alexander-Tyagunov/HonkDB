//! The Unix socket: who can use it, and what the server does with the folder and with old files.

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use tokio::net::UnixStream;

use super::super::socket::{HOST, Socket, check_folder};
use super::*;

/// A server with only a socket.
async fn start(change: impl FnOnce(&mut Socket)) -> Server {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let mut listeners = Listeners::open(None, Some(&dir.join("run"))).await.unwrap();
    change(listeners.socket.as_mut().unwrap());
    Server::start_on(listeners, dir, db, None, Limits::new(256 << 20))
}

fn path(server: &Server) -> PathBuf {
    server.dir.join("run").join(HOST)
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o777
}

/// The error of a start with this folder.
async fn refused(dir: &Path) -> String {
    match Listeners::open(None, Some(dir)).await {
        Ok(_) => panic!("{} is not refused", dir.display()),
        Err(error) => format!("{error:#}"),
    }
}

fn query(server: &Server, host: &str) -> String {
    let head = server.login(Role::Read);
    let request = request("POST", "/v1/query", &head, r#"{"query": "items"}"#);
    request.replacen("Host: 127.0.0.1", &format!("Host: {host}"), 1)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_has_the_same_rules_as_a_port() {
    let server = start(|_| ()).await;
    let path = path(&server);
    assert_eq!((mode(path.parent().unwrap()), mode(&path)), (0o700, 0o600));
    let send = async |text: String| exchange(UnixStream::connect(&path).await.unwrap(), text).await;
    let (status, answer) = send(query(&server, HOST)).await;
    assert_eq!(status, 200, "{answer}");
    // A page in a browser can reach a port only, but the check of the name is the same.
    for host in ["127.0.0.1", "localhost", "evil.example", "lobster.sock.evil.example", ""] {
        assert_eq!(send(query(&server, host)).await.0, 421, "{host}");
    }
    let twice = query(&server, &format!("{HOST}\r\nHost: {HOST}"));
    assert!([400, 421].contains(&send(twice).await.0));
    let tools = request("POST", "/mcp", &server.login(Role::Read), &rpc("tools/list", &json!({})));
    let (status, answer) = send(tools.replacen("127.0.0.1", HOST, 1)).await;
    assert!(status == 200 && answer.contains("\"describe\""), "{status} {answer}");
    let without = query(&server, HOST).replace(&server.login(Role::Read), "");
    assert_eq!(send(without).await.0, 401);
    let write = insert("a").to_string();
    let write = request("POST", "/v1/write", &server.login(Role::Read), &write);
    assert_eq!(send(write.replacen("127.0.0.1", HOST, 1)).await.0, 403);
    server.stop().await;
    assert!(!path.exists());
}

/// Any program of the computer can fill the port.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_port_does_not_stop_the_socket() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let port = Some("127.0.0.1:0".parse().unwrap());
    let listeners = Listeners::open(port, Some(&dir.join("run"))).await.unwrap();
    let limits = Limits::new(256 << 20);
    let from = |i: usize| ["127.0.0.1", "127.0.0.2"][i % 2].parse().unwrap();
    let held: Vec<_> = (0..448).map(|i| limits.connection(from(i)).unwrap()).collect();
    let server = Server::start_on(listeners, dir, db, None, limits);
    let stream = UnixStream::connect(path(&server)).await.unwrap();
    let (status, answer) = exchange(stream, query(&server, HOST)).await;
    assert_eq!(status, 200, "{answer}");
    let (status, _) = exchange(server.connect().await, query(&server, "127.0.0.1")).await;
    assert_eq!(status, 0);
    drop(held);
    server.stop().await;
}

/// The name of the socket is no name for a port.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_does_not_take_the_name_of_the_socket() {
    let server = Server::start().await;
    assert_eq!(exchange(server.connect().await, query(&server, HOST)).await.0, 421);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_user_gets_no_answer() {
    let server = start(|socket| socket.user += 1).await;
    let stream = UnixStream::connect(path(&server)).await.unwrap();
    assert_eq!(exchange(stream, query(&server, HOST)).await, (0, String::new()));
    server.stop().await;
}

#[tokio::test]
async fn the_folder_must_be_private() {
    let dir = new_dir();
    let own = dir.join("own");
    fs::create_dir(&own).unwrap();
    for open in [0o755, 0o710, 0o701, 0o720] {
        fs::set_permissions(&own, fs::Permissions::from_mode(open)).unwrap();
        let error = refused(&own).await;
        assert!(error.contains("other users can open"), "{open:o}: {error}");
    }
    fs::set_permissions(&own, fs::Permissions::from_mode(0o700)).unwrap();
    let user = fs::metadata(&own).unwrap().uid();
    check_folder(&own, user).unwrap();
    let error = check_folder(&own, user + 1).unwrap_err().to_string();
    assert!(error.contains("another user"), "{error}");

    symlink(&own, dir.join("link")).unwrap();
    for link in ["link", "link/"] {
        assert!(refused(&dir.join(link)).await.contains("is not a folder"), "{link}");
    }
    fs::write(dir.join("file"), "x").unwrap();
    assert!(refused(&dir.join("file")).await.contains("is not a folder"));
    assert!(refused(&dir.join("x".repeat(100))).await.contains("too long"));
    assert_eq!(fs::read_dir(&own).unwrap().count(), 0);
}

#[tokio::test]
async fn only_an_old_socket_is_replaced() {
    let dir = new_dir();
    let run = dir.join("run");
    let first = Socket::new(&run).await.unwrap();
    assert!(refused(&run).await.contains("another server uses"));
    assert!(UnixStream::connect(first.path()).await.is_ok());
    let path = first.path().to_owned();
    drop(first);
    assert!(!path.exists());

    // Another program listens here.
    let other = UnixListener::bind(&path).unwrap();
    assert!(refused(&run).await.contains("another program answers"));
    // It is gone, and its file stays.
    drop(other);
    assert!(path.exists());
    let socket = Socket::new(&run).await.unwrap();
    // The server removes only its own file at its end.
    fs::remove_file(&path).unwrap();
    fs::write(&path, "mine").unwrap();
    drop(socket);
    assert!(refused(&run).await.contains("is not a socket"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    // Also not through a link.
    fs::remove_file(&path).unwrap();
    fs::write(dir.join("target"), "mine").unwrap();
    symlink(dir.join("target"), &path).unwrap();
    assert!(refused(&run).await.contains("is not a socket"));
    fs::remove_file(run.join("lobster.lock")).unwrap();
    symlink(dir.join("target"), run.join("lobster.lock")).unwrap();
    assert!(refused(&run).await.contains("cannot open"));
    assert_eq!(fs::read_to_string(dir.join("target")).unwrap(), "mine");
}

/// The copy is what a program has that the process starts at this moment. It must not keep the lock
/// when the socket is gone. The socket itself is the only owner of the lock, and must keep it.
#[tokio::test]
async fn only_the_socket_keeps_the_lock_of_the_folder() {
    let dir = new_dir();
    let run = dir.join("run");
    let first = Socket::new(&run).await.unwrap();
    let copy = first.copy_of_lock().unwrap();
    drop(first);
    let second = Socket::new(&run).await.unwrap();
    // The end of the old copy does not take the lock from the new server.
    drop(copy);
    assert!(refused(&run).await.contains("another server uses"));
    // The end of a copy does not take it either.
    drop(second.copy_of_lock().unwrap());
    assert!(refused(&run).await.contains("another server uses"));
    drop(second);
    drop(Socket::new(&run).await.unwrap());
}
