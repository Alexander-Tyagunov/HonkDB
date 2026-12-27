//! Tells systemd when the server has its addresses, and when it gives them up.
//!
//! Without this, a service of systemd counts as active before it has its port. Another program can have the port then,
//! and would get the token of a client that starts after the server.

use anyhow::Result;

/// The server has all its addresses. This is an error when systemd waits for the message and cannot get it.
pub fn ready() -> Result<()> {
    send("READY=1")
}

/// The server stops, so another program can get the port soon.
pub fn stopping() {
    // The server stops also when nobody hears it.
    let _ = send("STOPPING=1");
}

#[cfg(not(target_os = "linux"))]
fn send(_: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn send(text: &str) -> Result<()> {
    use anyhow::Context;

    match std::env::var_os("NOTIFY_SOCKET").filter(|name| !name.is_empty()) {
        Some(name) => send_to(&name, text).context("cannot send a message to NOTIFY_SOCKET"),
        None => Ok(()),
    }
}

#[cfg(target_os = "linux")]
fn send_to(name: &std::ffi::OsStr, text: &str) -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};

    let address = match name.as_bytes().strip_prefix(b"@") {
        Some(name) => SocketAddr::from_abstract_name(name)?,
        None => SocketAddr::from_pathname(name)?,
    };
    let socket = UnixDatagram::unbound()?;
    // A full queue must not hold the server for ever.
    socket.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
    socket.send_to_addr(text.as_bytes(), &address).map(drop)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::ffi::OsString;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};

    use super::*;

    #[test]
    fn both_kinds_of_names_get_the_message() {
        let dir = crate::test_dir::TestDir::new("notify");
        let path = dir.join("socket");
        let name = format!("lobster-notify-{}", std::process::id());
        let sockets = [
            (path.clone().into_os_string(), SocketAddr::from_pathname(&path).unwrap()),
            (OsString::from(format!("@{name}")), SocketAddr::from_abstract_name(&name).unwrap()),
        ];
        for (name, address) in sockets {
            let socket = UnixDatagram::bind_addr(&address).unwrap();
            send_to(&name, "READY=1").unwrap();
            let mut bytes = [0; 16];
            let length = socket.recv(&mut bytes).unwrap();
            assert_eq!(&bytes[..length], b"READY=1");
        }
        assert!(send_to(dir.join("missing").as_os_str(), "READY=1").is_err());
    }
}
