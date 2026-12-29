//! Makes a token on a server whose owner can sign in there with `ssh`, for the desktop app.
//!
//! `ssh` runs one fixed command at the other computer. It adds a user to the database of the package for Ubuntu and
//! Debian, and prints its token, which comes back through `ssh` only. The person said yes to this before. The name of the
//! user is the only part that changes, and it has no character with a meaning for a shell.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::thread;

use anyhow::{Context, Result, anyhow, bail, ensure};
use honk_connections::access::{is_user, words};
use honk_connections::fields::token_in;
use zeroize::Zeroizing;

use super::asks::{self, Asks};
use super::options::{ASKS, FIXED, REFUSED};
use super::reach::{Reached, To, asked, reach};
use super::tunnel::find_ssh;

const MOST: u64 = 64 << 10;

/// Adds the user `name`, and returns its token. What `ssh` and the server say goes to the errors of this program.
///
/// `sudo` can want the password of the person. It gets the secret only when `ssh` gave the same one to this computer as
/// the password before. The passphrase of a key never goes there.
pub fn add_user(to: &To, secret: &Zeroizing<String>, name: &str) -> Result<Zeroizing<String>> {
    ensure!(is_user(name), "this is not a name for a user");
    let host = to.ssh.as_ref().context("this needs a connection with ssh")?;
    let is_root = host.user.as_deref() == Some("root");
    let (asks, route) = asked(to, host, secret.clone())?;
    let end = route.end()?;
    let mut answer = run(&asks, &end, &words(name, is_root, false), None)?;
    if !answer.is_good && !is_root && answer.errors.contains("sudo:") && asks.gave_password() {
        answer = run(&asks, &end, &words(name, is_root, true), Some(secret))?;
    }
    if !answer.is_good {
        let _ = io::stderr().write_all(answer.errors.as_bytes());
    }
    if let Some(unknown) = asks.open() {
        return Err(unknown.into());
    }
    if !answer.is_good && answer.errors.contains(REFUSED) {
        bail!("{host} did not accept this SSH user with this password or key");
    }
    if !answer.is_good {
        bail!("the app cannot make a token on this server");
    }
    let token = token_in(&answer.output).filter(|token| token.starts_with("hnk_"));
    token.context("the server gave no token")
}

/// Connects, and has the server add a user at the same time. `made` gets the token as soon as it is there, also when
/// the connection then does not come: the server has the user now. `is_there` runs after the way is there.
///
/// Both need one `ssh` each, and none needs the answer of the other one. So this takes the time of the longer one, and
/// not the sum.
pub fn reach_with_user(
    to: &To,
    secret: &Zeroizing<String>,
    name: &str,
    is_there: &(impl Fn() -> Result<()> + Sync),
    made: impl FnOnce(Zeroizing<String>) -> Result<()>,
) -> Result<Reached> {
    thread::scope(|scope| {
        let own = secret.clone();
        let reached = scope.spawn(move || {
            let reached = reach(to, own)?;
            is_there()?;
            anyhow::Ok(reached)
        });
        made(add_user(to, secret, name)?)?;
        reached.join().map_err(|_| anyhow!("the connection stopped"))?
    })
}

struct Answer {
    is_good: bool,
    output: Zeroizing<String>,
    errors: String,
}

/// Runs one command at the other computer.
fn run(asks: &Asks, end: &[OsString], words: &str, input: Option<&str>) -> Result<Answer> {
    let mut ssh = Command::new(find_ssh()?);
    ssh.arg("-T");
    for option in FIXED.iter().chain(&["ClearAllForwardings=yes", "ConnectTimeout=30"]).chain(&ASKS)
    {
        ssh.args(["-o", option]);
    }
    ssh.args(end).arg(words);
    asks::prepare(&asks.folder(), |name, value| {
        ssh.env(name, value);
    })?;
    ssh.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut ssh, crate::console::NO_WINDOW);
    let mut ssh = ssh.spawn().context("cannot start ssh")?;
    // Without a text, the input ends at once.
    if let (Some(mut to), Some(text)) = (ssh.stdin.take(), input) {
        // An error here has its reason in the end of `ssh`.
        let _ = to.write_all(text.as_bytes()).and_then(|()| to.write_all(b"\n"));
    }
    let errors = ssh.stderr.take();
    let errors = thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut errors) = errors {
            let _ = errors.by_ref().take(MOST).read_to_end(&mut bytes);
            // A program that fills its output would wait for ever.
            let _ = io::copy(&mut errors, &mut io::sink());
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let mut output = Zeroizing::new(String::with_capacity(MOST as usize));
    if let Some(from) = ssh.stdout.take() {
        from.take(MOST).read_to_string(&mut output).context("the server sent no text")?;
    }
    let is_good = ssh.wait()?.success();
    Ok(Answer { is_good, output, errors: errors.join().unwrap_or_default() })
}
