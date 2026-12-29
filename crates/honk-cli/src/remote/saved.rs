//! A saved connection for the process of its database, see [`crate::web_view::saved`].

use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use honk_connections::{Known, Place, Proxy};

use super::host::Host;
use super::link::name;
use super::reach::To;

/// How to reach the server of a place. `trusted` is the fingerprint of a new computer that the person accepted.
pub fn to(place: Place, trusted: Option<String>) -> Result<To> {
    let known = Known::Cloud(place);
    ensure!(known.is_possible(), "this address is not possible");
    let Known::Cloud(place) = known else { unreachable!("it is a server") };
    ensure!(place.login.is_none(), "this server is in the key ring");
    let (ssh, key, host) = place.way();
    let read = |host: &str| -> Result<Host> {
        Host::read(Path::new(&format!("ssh://{host}")))?.context("this is not an address of ssh")
    };
    let settings = place.has_settings();
    let proxy = match place.proxy() {
        Some(Proxy::Google(google)) => Some(google.command().map_err(|error| anyhow!(error))?),
        Some(Proxy::Command(command)) => Some(command.clone()),
        None => None,
    };
    Ok(To {
        ssh: ssh.map(read).transpose()?,
        host: name(host)?,
        port: place.port,
        key: key.map(Into::into),
        proxy,
        settings,
        known: place.proof().map(str::to_owned),
        trusted,
        cert: place.cert.clone(),
    })
}
