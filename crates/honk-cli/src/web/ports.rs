//! The two addresses for browsers.
//!
//! A browser can open `localhost` at 127.0.0.1 and at `::1`. A program of any user can take the one
//! that is free, and then the browser shows the page of that program at our address. So this server
//! holds both, or does not run.
//!
//! `bind` of the standard library sets `SO_REUSEADDR` on Unix, which a restart at the same port
//! needs. It does not let two programs listen at one exact address. A program that listens at all
//! addresses of the computer gets no connection for these two. Nothing here sets `SO_REUSEPORT`.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener as StdListener};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Interval, MissedTickBehavior, interval};

/// The most ports to try when the person did not select one.
const TRIES: usize = 64;
/// The time between two tries to get `::1` on a computer that has no IPv6 now.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });

type Bind = Box<dyn Fn(SocketAddr) -> io::Result<StdListener> + Send + Sync>;

pub struct Ports {
    port: u16,
    four: TcpListener,
    /// `None` while the computer has no `::1`.
    six: Option<TcpListener>,
    bind: Bind,
    again: Interval,
}

impl Ports {
    /// Takes both addresses. Port 0 means any port that is free at both.
    pub fn open(port: u16) -> Result<Self> {
        Self::open_with(port, Box::new(StdListener::bind::<SocketAddr>))
    }

    fn open_with(port: u16, bind: Bind) -> Result<Self> {
        for _ in 0..TRIES {
            let four = take(&bind, Ipv4Addr::LOCALHOST.into(), port)?;
            let four = four.context("this computer has no address 127.0.0.1")?;
            let found = four.local_addr()?.port();
            // After an error, `four` closes here.
            let six = match take(&bind, Ipv6Addr::LOCALHOST.into(), found) {
                Err(_) if port == 0 => continue,
                six => six?,
            };
            let mut again = interval(LOOK_AGAIN);
            again.set_missed_tick_behavior(MissedTickBehavior::Delay);
            return Ok(Self { port: found, four, six, bind, again });
        }
        bail!("no port is free at both 127.0.0.1 and ::1")
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Waits for a connection. After an error, the server must stop: a browser could reach another
    /// program at one of the addresses.
    pub async fn accept(&mut self) -> Result<(TcpStream, SocketAddr)> {
        loop {
            let accepted = tokio::select! {
                accepted = self.four.accept() => accepted,
                accepted = async {
                    match &self.six {
                        Some(six) => six.accept().await,
                        None => std::future::pending().await,
                    }
                } => accepted,
                _ = self.again.tick(), if self.six.is_none() => {
                    self.six = take(&self.bind, Ipv6Addr::LOCALHOST.into(), self.port)?;
                    continue;
                }
            };
            match accepted {
                Ok(accepted) => return Ok(accepted),
                // Usually there are too many open files. Some connections must end first.
                Err(error) if is_short(&error) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => return Err(error).context("cannot listen any more"),
            }
        }
    }
}

/// Returns `None` when the computer does not have this address.
fn take(bind: &Bind, ip: IpAddr, port: u16) -> Result<Option<TcpListener>> {
    let address = SocketAddr::new(ip, port);
    let listener = match bind(address) {
        Err(error) if is_missing(&error) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => bail!(
            "another program uses {address}. A browser could open its page in place of this program. \
             Stop that program or use another port"
        ),
        listener => listener.with_context(|| format!("cannot listen on {address}"))?,
    };
    listener.set_nonblocking(true)?;
    Ok(Some(TcpListener::from_std(listener)?))
}

fn is_missing(error: &io::Error) -> bool {
    #[cfg(unix)]
    if error.raw_os_error() == Some(rustix::io::Errno::AFNOSUPPORT.raw_os_error()) {
        return true;
    }
    error.kind() == io::ErrorKind::AddrNotAvailable
}

/// Tells if an error of `accept` is about one connection or about a lack that can end.
pub(super) fn is_short(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        use rustix::io::Errno;
        let lacks = [Errno::MFILE, Errno::NFILE, Errno::NOBUFS, Errno::NOMEM];
        if lacks.iter().any(|lack| error.raw_os_error() == Some(lack.raw_os_error())) {
            return true;
        }
    }
    use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};
    matches!(error.kind(), ConnectionAborted | ConnectionReset | Interrupted)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    const BOTH: [&str; 2] = ["127.0.0.1", "::1"];

    fn at(ip: &str, port: u16) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), port)
    }

    /// WEB-27
    #[tokio::test]
    async fn a_port_that_is_taken_at_one_address_is_refused() {
        for ip in BOTH {
            let other = StdListener::bind(at(ip, 0)).unwrap();
            let port = other.local_addr().unwrap().port();
            let error = Ports::open(port).err().unwrap().to_string();
            assert!(error.contains("another program uses") && error.contains(ip), "{error}");
            // It gave the first address back.
            for ip in BOTH.into_iter().filter(|free| *free != ip) {
                drop(StdListener::bind(at(ip, port)).unwrap());
            }
        }
    }

    /// WEB-27
    #[tokio::test]
    async fn another_program_gets_no_connection_while_this_one_runs() {
        let mut ports = Ports::open(0).unwrap();
        let port = ports.port();
        for ip in BOTH {
            let error = StdListener::bind(at(ip, port)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AddrInUse, "{ip}");
        }
        for all in ["0.0.0.0", "::"] {
            // Some systems refuse this, and others give the connections to the exact address.
            let other = StdListener::bind(at(all, port));
            for ip in BOTH {
                let own = TcpStream::connect(at(ip, port)).await.unwrap().local_addr().unwrap();
                let accepted = tokio::time::timeout(Duration::from_secs(1), ports.accept());
                assert_eq!(accepted.await.unwrap().unwrap().1, own, "{all} {ip}");
            }
            drop(other);
        }
    }

    /// WEB-27
    #[tokio::test]
    async fn a_port_that_the_system_selects_is_free_at_both_addresses() {
        let is_first = AtomicBool::new(true);
        let ports = Ports::open_with(
            0,
            Box::new(move |address| {
                if address.is_ipv6() && is_first.swap(false, Ordering::Relaxed) {
                    return Err(io::ErrorKind::AddrInUse.into());
                }
                StdListener::bind(address)
            }),
        );
        assert!(ports.unwrap().six.is_some());
    }

    /// WEB-27
    #[tokio::test]
    async fn a_computer_that_gets_ipv6_later_needs_both_addresses() {
        for is_taken in [false, true] {
            let has_six = Arc::new(AtomicBool::new(false));
            let has = Arc::clone(&has_six);
            let bind = move |address: SocketAddr| match address.is_ipv6() {
                true if !has.load(Ordering::Relaxed) => Err(io::ErrorKind::AddrNotAvailable.into()),
                _ => StdListener::bind(address),
            };
            let mut ports = Ports::open_with(0, Box::new(bind)).unwrap();
            assert!(ports.six.is_none());
            let port = ports.port();
            let other = is_taken.then(|| StdListener::bind(at("::1", port)).unwrap());
            has_six.store(true, Ordering::Relaxed);
            let accepted = tokio::time::timeout(Duration::from_millis(300), ports.accept()).await;
            if is_taken {
                assert!(accepted.unwrap().unwrap_err().to_string().contains("another program"));
            } else {
                assert!(accepted.is_err() && ports.six.is_some());
            }
            drop(other);
        }
    }

    #[test]
    fn only_a_short_lack_or_one_bad_connection_lets_the_server_continue() {
        assert!(is_short(&io::ErrorKind::ConnectionAborted.into()));
        for error in [io::ErrorKind::InvalidInput, io::ErrorKind::NotConnected] {
            assert!(!is_short(&error.into()));
        }
    }
}
