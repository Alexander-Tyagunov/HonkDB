//! Makes a token on a server whose owner can sign in there with `ssh`, for the desktop app.
//!
//! `ssh` runs one fixed command at the other computer. It adds a user to the database of the package for Ubuntu and
//! Debian, and prints its token, which comes back through `ssh` only. The person said yes to this before. The name of the
//! user is the only part that changes, and it has no character with a meaning for a shell.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use honk_connections::access::{is_user, words};
use honk_connections::fields::token_in;
use zeroize::Zeroizing;

use super::asks;
use super::options::{ASKS, FIXED};
use super::reach::{To, asked};
use super::tunnel::find_ssh;

const MOST: u64 = 64 << 10;

/// Adds the user `name`, and returns its token. What `ssh` and the server say goes to the errors of this program.
pub fn add_user(to: &To, secret: Zeroizing<String>, name: &str) -> Result<Zeroizing<String>> {
    ensure!(is_user(name), "this is not a name for a user");
    let host = to.ssh.as_ref().context("this needs a connection with ssh")?;
    // The same password as for `ssh`, and only to the same computer.
    let password = (to.key.is_none() && !secret.is_empty()).then(|| secret.clone());
    let (asks, route) = asked(to, host, secret)?;
    let mut ssh = Command::new(find_ssh()?);
    ssh.arg("-T");
    for option in FIXED.iter().chain(&["ClearAllForwardings=yes", "ConnectTimeout=30"]).chain(&ASKS)
    {
        ssh.args(["-o", option]);
    }
    ssh.args(route.end()?);
    ssh.arg(words(name, host.user.as_deref() == Some("root"), password.is_some()));
    asks::prepare(&asks.folder(), |name, value| {
        ssh.env(name, value);
    })?;
    ssh.stdin(Stdio::piped()).stdout(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut ssh, crate::console::NO_WINDOW);
    let mut ssh = ssh.spawn().context("cannot start ssh")?;
    if let (Some(mut input), Some(password)) = (ssh.stdin.take(), password) {
        // An error here has its reason in the end of `ssh`.
        let _ = input.write_all(password.as_bytes()).and_then(|()| input.write_all(b"\n"));
    }
    let mut output = Zeroizing::new(String::with_capacity(MOST as usize));
    if let Some(from) = ssh.stdout.take() {
        from.take(MOST).read_to_string(&mut output).context("the server sent no text")?;
    }
    let is_good = ssh.wait()?.success();
    if let Some(unknown) = asks.open() {
        return Err(unknown.into());
    }
    if !is_good {
        bail!("the app cannot make a token on this server");
    }
    token_in(&output).filter(|token| token.starts_with("hnk_")).context("the server gave no token")
}
