//! The addresses on which the server listens.

use std::future::poll_fn;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::task::Poll;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::net::{TcpListener, TcpSocket, TcpStream};

use super::socket::{self, Socket};

const V4: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const V6: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);
/// The system selects a port when the owner wants any, and another program can have it already on
/// the other address.
const TRIES: usize = 20;
/// A program on this computer answers much faster.
const ANSWER_TIME: Duration = Duration::from_secs(1);

/// A new connection.
pub enum Incoming {
    Port(TcpStream, SocketAddr),
    Socket(socket::Stream),
}

pub struct Listeners {
    all: Vec<TcpListener>,
    pub socket: Option<Socket>,
    /// This computer had no IPv6 yet, so the server has only the address of IPv4.
    pub is_without_ipv6: bool,
}

impl Listeners {
    /// Takes the port, the socket in the folder `dir`, or both.
    pub async fn open(address: Option<SocketAddr>, dir: Option<&Path>) -> Result<Self> {
        let socket = match dir {
            Some(dir) => Some(Socket::new(dir).await?),
            None => None,
        };
        let ports = match address {
            Some(address) => Self::new(address).await?,
            None => Self { all: Vec::new(), socket: None, is_without_ipv6: false },
        };
        Ok(Self { socket, ..ports })
    }

    pub async fn new(address: SocketAddr) -> Result<Self> {
        let ips = match address.ip() {
            ip if ip.is_loopback() => vec![ip, V4, V6],
            ip if ip.is_unspecified() => vec![V4, V6],
            ip => vec![ip],
        };
        if address.port() != 0 {
            for ip in ips {
                refuse_taken(SocketAddr::new(ip, address.port())).await?;
            }
        }
        Self::with(address, TcpListener::bind).await
    }

    /// Takes the port on both addresses of this computer itself, or on none. `bind` is another one
    /// in a test.
    pub(super) async fn with<F>(address: SocketAddr, bind: impl Fn(SocketAddr) -> F) -> Result<Self>
    where
        F: Future<Output = io::Result<TcpListener>>,
    {
        let others: &[IpAddr] = match address.ip() {
            ip if ip.is_loopback() => &[V4, V6],
            // All addresses of IPv4 do not include the one of IPv6.
            IpAddr::V4(ip) if ip.is_unspecified() => &[V6],
            _ => &[],
        };
        let mut tries = if address.port() == 0 { TRIES } else { 1 };
        'again: loop {
            tries -= 1;
            let first = bind(address).await;
            let first = first.with_context(|| format!("cannot listen on {address}"))?;
            let port = first.local_addr()?.port();
            let mut found = Self { all: vec![first], socket: None, is_without_ipv6: false };
            for ip in others.iter().filter(|ip| **ip != address.ip()) {
                let other = SocketAddr::new(*ip, port);
                match bind(other).await {
                    Ok(listener) => found.all.push(listener),
                    Err(error) if *ip == V6 && is_missing(&error) => found.is_without_ipv6 = true,
                    Err(error) if error.kind() == io::ErrorKind::AddrInUse && tries > 0 => {
                        continue 'again;
                    }
                    Err(error) => bail!(
                        "cannot listen on {other}: {error}. The server needs this port on \
                         {address} and on {other}. Stop the other program, or use another port \
                         with --listen"
                    ),
                }
            }
            return Ok(found);
        }
    }

    /// Takes the address of IPv6 when the computer has it now. An error means that another program
    /// can have it, and then the server must stop.
    pub async fn take_ipv6(&mut self) -> Result<Option<SocketAddr>> {
        let address = SocketAddr::new(V6, self.all[0].local_addr()?.port());
        refuse_taken(address).await?;
        match listen_now(address) {
            Ok(listener) => {
                self.all.push(listener);
                self.is_without_ipv6 = false;
                Ok(Some(address))
            }
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot listen on {address}")),
        }
    }

    pub fn addresses(&self) -> io::Result<Vec<SocketAddr>> {
        self.all.iter().map(TcpListener::local_addr).collect()
    }

    pub async fn accept(&self) -> io::Result<Incoming> {
        poll_fn(|context| {
            if let Some(socket) = &self.socket
                && let Poll::Ready(accepted) = socket.poll_accept(context)
            {
                return Poll::Ready(accepted.map(Incoming::Socket));
            }
            for listener in &self.all {
                if let Poll::Ready(accepted) = listener.poll_accept(context) {
                    let port = |(stream, from)| Incoming::Port(stream, from);
                    return Poll::Ready(accepted.map(port));
                }
            }
            Poll::Pending
        })
        .await
    }
}

/// macOS gives a port also when another program has it on all addresses, such as `0.0.0.0`. So this asks
/// whether somebody answers there already.
async fn refuse_taken(address: SocketAddr) -> Result<()> {
    let answer = tokio::time::timeout(ANSWER_TIME, TcpStream::connect(address)).await;
    if matches!(answer, Ok(Ok(_))) {
        bail!(
            "another program answers on {address} already. Stop it, or use another port with --listen"
        );
    }
    Ok(())
}

/// As `TcpListener::bind`, without a wait.
fn listen_now(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = TcpSocket::new_v6()?;
    // On Windows, this option would share the port.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(address)?;
    socket.listen(1024)
}

/// The computer does not have this kind of address. Each other error is a reason to stop.
fn is_missing(error: &io::Error) -> bool {
    #[cfg(unix)]
    let is_unsupported =
        error.raw_os_error() == Some(rustix::io::Errno::AFNOSUPPORT.raw_os_error());
    #[cfg(windows)]
    let is_unsupported = error.raw_os_error() == Some(10047);
    #[cfg(not(any(unix, windows)))]
    let is_unsupported = false;
    is_unsupported || error.kind() == io::ErrorKind::AddrNotAvailable
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ip: IpAddr, port: u16) -> SocketAddr {
        SocketAddr::new(ip, port)
    }

    /// A port that is free on both addresses.
    async fn free_port() -> u16 {
        let all = Listeners::new(at(V4, 0)).await.unwrap();
        all.addresses().unwrap()[0].port()
    }

    #[tokio::test]
    async fn the_server_has_its_port_on_both_addresses() {
        for ip in [V4, V6] {
            let all = Listeners::new(at(ip, 0)).await.unwrap();
            let addresses = all.addresses().unwrap();
            let port = addresses[0].port();
            assert_eq!(addresses, [at(ip, port), at(if ip == V4 { V6 } else { V4 }, port)]);
            for address in addresses {
                let client = TcpStream::connect(address).await.unwrap();
                let Incoming::Port(stream, from) = all.accept().await.unwrap() else { panic!() };
                assert_eq!(from, client.local_addr().unwrap());
                assert_eq!(stream.local_addr().unwrap(), address);
                assert!(TcpListener::bind(address).await.is_err(), "{address}");
            }
        }
    }

    #[tokio::test]
    async fn a_taken_port_on_one_address_is_an_error() {
        for taken in [V4, V6] {
            let port = free_port().await;
            let _other = TcpListener::bind(at(taken, port)).await.unwrap();
            for listen in [V4, V6] {
                let error = Listeners::new(at(listen, port)).await.err().unwrap().to_string();
                assert!(error.contains(&at(taken, port).to_string()), "{listen}: {error}");
            }
        }
        let port = free_port().await;
        let _other = TcpListener::bind(at(V6, port)).await.unwrap();
        let all = SocketAddr::from(([0, 0, 0, 0], port));
        assert!(Listeners::new(all).await.is_err());
    }

    #[tokio::test]
    async fn a_program_on_all_addresses_has_the_port_too() {
        for all in ["0.0.0.0", "::"] {
            let port = free_port().await;
            let _other = TcpListener::bind(at(all.parse().unwrap(), port)).await.unwrap();
            for listen in [V4, V6, "0.0.0.0".parse().unwrap()] {
                let error = Listeners::new(at(listen, port)).await.err();
                let error = error.unwrap_or_else(|| panic!("{all} and {listen}")).to_string();
                assert!(error.contains("another program answers"), "{error}");
            }
        }
        // The same is so for the address that the server takes later.
        let mut server = Listeners::new(at(V4, 0)).await.unwrap();
        server.all.pop();
        let port = server.addresses().unwrap()[0].port();
        // Linux does not give the port to the other program.
        if let Ok(_other) = TcpListener::bind(at("::".parse().unwrap(), port)).await {
            assert!(server.take_ipv6().await.is_err());
        }
    }

    /// A server for a network does not open a port on this computer itself.
    #[tokio::test]
    async fn only_a_local_address_brings_the_other_one() {
        let asked = async |listen: &str| {
            let all = std::sync::Mutex::new(Vec::new());
            let bind = |address: SocketAddr| {
                all.lock().unwrap().push(address.ip().to_string());
                TcpListener::bind(at(V4, 0))
            };
            Listeners::with(listen.parse().unwrap(), bind).await.unwrap();
            all.into_inner().unwrap()
        };
        assert_eq!(asked("192.0.2.1:7600").await, ["192.0.2.1"]);
        assert_eq!(asked("[2001:db8::1]:7600").await, ["2001:db8::1"]);
        assert_eq!(asked("127.0.0.1:7600").await, ["127.0.0.1", "::1"]);
        assert_eq!(asked("[::1]:7600").await, ["::1", "127.0.0.1"]);
        assert_eq!(asked("127.0.0.2:7600").await, ["127.0.0.2", "127.0.0.1", "::1"]);
        assert_eq!(asked("0.0.0.0:7600").await, ["0.0.0.0", "::1"]);
    }

    #[tokio::test]
    async fn a_computer_without_ipv6_is_not_a_surprise() {
        let without = |kind: io::Error| {
            let code = kind.raw_os_error();
            move |address: SocketAddr| async move {
                match (address.ip(), code) {
                    (V6, Some(code)) => Err(io::Error::from_raw_os_error(code)),
                    (V6, None) => Err(io::ErrorKind::AddrNotAvailable.into()),
                    _ => TcpListener::bind(address).await,
                }
            }
        };
        let missing = without(io::ErrorKind::AddrNotAvailable.into());
        let found = Listeners::with(at(V4, 0), &missing).await.unwrap();
        assert!(found.is_without_ipv6 && found.addresses().unwrap().len() == 1);
        // The owner wants exactly this address.
        assert!(Listeners::with(at(V6, 0), &missing).await.is_err());
        #[cfg(unix)]
        {
            use rustix::io::Errno;
            let kind = |errno: Errno| without(io::Error::from_raw_os_error(errno.raw_os_error()));
            let found = Listeners::with(at(V4, 0), kind(Errno::AFNOSUPPORT)).await.unwrap();
            assert!(found.is_without_ipv6);
            // Another reason does not mean that there is no IPv6.
            for errno in [Errno::ACCESS, Errno::MFILE, Errno::ADDRINUSE] {
                assert!(Listeners::with(at(V4, 0), kind(errno)).await.is_err(), "{errno}");
            }
        }
    }
}
