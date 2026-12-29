//! The connection of the program `ssh` to the computer of the server.
//!
//! `ssh` gives this computer a socket in a private folder, and sends all that arrives there to
//! `honk serve` on the other computer. HonkDB has no code for SSH: the program of the system knows
//! the keys, the agent and the settings of the person, and checks the other computer.
//!
//! `ssh` must never stay behind. So a small process of its own, the guard, starts it. The guard holds one
//! end of a pipe, and the system closes the other end when this program ends, also after `kill -9`. Then
//! the guard ends `ssh` and removes the folder.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process};
use tokio::signal::unix::{SignalKind, signal};

use super::asks;
use super::host::Host;
pub use super::options::Questions;
use super::options::{ASKS, FIXED, NEW, Route, answers};
use crate::folder::Folder;
use crate::web::identity::SOCKET;
use crate::web_view::{START_PAGE, input_end};

const LOOK: Duration = Duration::from_millis(50);
/// `ssh` can end the program of a `ProxyCommand` in this time.
const END: Duration = Duration::from_secs(2);

/// With yes, our own forwarding would go away too.
const FORWARDS: &str = "ClearAllForwardings=no";

/// Holds the connection of `honk` to another computer, and ends it. Only `honk` starts this
#[derive(clap::Args)]
pub struct Guard {
    host: PathBuf,
    port: u16,
    folder: PathBuf,
    /// Without a question, also when there is a terminal or a program that asks in a window
    #[arg(long)]
    silent: bool,
    /// The computer of the server, as the other computer sees it
    #[arg(long, default_value = super::options::LOCAL)]
    to: String,
    #[arg(long)]
    key: Option<PathBuf>,
    #[arg(long)]
    proxy: Option<String>,
    #[arg(long)]
    alias: Option<String>,
    /// `ssh` reads no settings file
    #[arg(long)]
    no_settings: bool,
    /// The folder of the program that answers the questions of `ssh`
    #[arg(long)]
    asks: Option<PathBuf>,
}

impl Guard {
    fn route(&self) -> Result<Route> {
        let host = Host::read(&self.host)?.context("this is not an address for ssh")?;
        let (to, key, asks) = (self.to.clone(), self.key.clone(), self.asks.clone());
        let (proxy, alias) = (self.proxy.clone(), self.alias.clone());
        let (port, settings) = (self.port, !self.no_settings);
        Ok(Route { host, to, port, key, proxy, alias, settings, asks })
    }
}

pub struct Tunnel {
    guard: Child,
    pub folder: Folder,
    host: Host,
}

impl Tunnel {
    /// Returns when the socket is there. `ssh` can ask the person for a password before that, so this has
    /// no limit of time.
    pub fn open(route: Route, questions: Questions) -> Result<Self> {
        let temp = env::temp_dir();
        check_folder(&temp)?;
        let folder = Folder::new(&temp)?;
        let mut guard = Command::new(env::current_exe()?);
        guard.arg("ssh-guard").arg(format!("ssh://{}", route.host));
        guard.arg(route.port.to_string()).arg(&*folder).arg(format!("--to={}", route.to));
        for (name, text) in [("proxy", &route.proxy), ("alias", &route.alias)] {
            if let Some(text) = text {
                guard.arg(format!("--{name}={text}"));
            }
        }
        for (name, path) in [("--key", &route.key), ("--asks", &route.asks)] {
            if let Some(path) = path {
                guard.arg(name).arg(path);
            }
        }
        if !route.settings {
            guard.arg("--no-settings");
        }
        if questions == Questions::Never {
            guard.arg("--silent");
        }
        guard.stdin(Stdio::piped()).stdout(Stdio::null());
        let guard = guard.spawn().context("cannot start the process for ssh")?;
        let mut tunnel = Self { guard, folder, host: route.host };
        while !tunnel.folder.join(SOCKET).exists() {
            if tunnel.is_over() {
                bail!("there is no SSH connection to {}", tunnel.host);
            }
            thread::sleep(LOOK);
        }
        Ok(tunnel)
    }

    pub fn is_over(&mut self) -> bool {
        !matches!(self.guard.try_wait(), Ok(None))
    }

    /// Waits for the end of the connection.
    pub async fn end(&mut self) {
        while !self.is_over() {
            tokio::time::sleep(LOOK).await;
        }
    }

    pub fn lost(&self) -> anyhow::Error {
        anyhow::anyhow!("the SSH connection to {} ended", self.host)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        drop(self.guard.stdin.take());
        // The guard always ends, because it kills `ssh` after a short time.
        let _ = self.guard.wait();
    }
}

/// `ssh` reads some characters in the path of a socket in its own way.
fn check_folder(folder: &Path) -> Result<()> {
    let is_plain = |b: &u8| b.is_ascii_alphanumeric() || b"/._-+".contains(b);
    if !folder.is_absolute() || !folder.as_os_str().as_encoded_bytes().iter().all(is_plain) {
        bail!(
            "ssh cannot use the temporary folder {}. Set TMPDIR to a full path with only letters, \
             digits and . _ - +",
            folder.display()
        );
    }
    Ok(())
}

/// The program `ssh` from a full path of `PATH`. A relative one can be a folder of somebody else.
pub fn find_ssh() -> Result<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let is_program = |path: &PathBuf| {
        fs::metadata(path)
            .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    };
    let all = env::split_paths(&path).filter(|folder| folder.is_absolute());
    let mut all = all.map(|folder| folder.join("ssh")).filter(is_program);
    all.next().context("there is no program ssh in PATH. Install the OpenSSH client")
}

fn arguments(
    folder: &Path,
    route: &Route,
    has_terminal: bool,
    knows_new: bool,
) -> Result<Vec<OsString>> {
    let mut all: Vec<OsString> = vec!["-N".into(), "-T".into()];
    let asks = if route.asks.is_some() { &ASKS } else { answers(has_terminal) };
    for option in FIXED.iter().chain([&FORWARDS]).chain(asks).chain(knows_new.then_some(&NEW)) {
        all.extend(["-o".into(), (*option).into()]);
    }
    let mut forward = folder.join(SOCKET).into_os_string();
    forward.push(format!(":{}", route.target()));
    all.extend(["-L".into(), forward]);
    all.extend(route.end()?);
    Ok(all)
}

/// The process of its own.
pub fn guard(guard: &Guard) -> Result<ExitCode> {
    let result = hold(guard);
    // The program itself removes them too, but not after `kill -9`. No other files are removed.
    for name in [SOCKET, START_PAGE] {
        let _ = fs::remove_file(guard.folder.join(name));
    }
    let _ = fs::remove_dir(&guard.folder);
    if let Some(folder) = &guard.asks {
        asks::remove(folder);
    }
    result.map(|()| ExitCode::SUCCESS)
}

fn hold(guard: &Guard) -> Result<()> {
    let route = guard.route()?;
    check_folder(&guard.folder)?;
    if guard.silent {
        // `ssh` starts a second one for a ProxyJump, and that one does not get our options. Without this
        // terminal it cannot ask there either.
        rustix::process::setsid()?;
    }
    let ssh = find_ssh()?;
    let mut knows = Command::new(&ssh);
    knows.args(["-o", NEW, "-V"]);
    knows.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let knows_new = knows.status().is_ok_and(|status| status.success());
    let has_terminal = fs::File::open("/dev/tty").is_ok();

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        // A signal goes to all processes of a terminal. From here on it does not end this one early.
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        let mut quit = signal(SignalKind::quit())?;
        let mut ssh = Command::new(&ssh);
        ssh.args(arguments(&guard.folder, &route, has_terminal, knows_new)?);
        if let Some(folder) = &route.asks {
            asks::prepare(folder, |name, value| {
                ssh.env(name, value);
            })?;
        } else if guard.silent {
            // The same for a question in a window.
            ssh.env_remove("SSH_ASKPASS").env("SSH_ASKPASS_REQUIRE", "never");
        }
        let ssh = ssh.stdin(Stdio::null()).stdout(Stdio::null()).spawn();
        let mut ssh = ssh.context("cannot start ssh")?;
        let ended = async {
            while matches!(ssh.try_wait(), Ok(None)) {
                tokio::time::sleep(LOOK).await;
            }
        };
        tokio::select! {
            () = ended => {}
            () = input_end() => {}
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
            _ = quit.recv() => {}
        }
        end(&mut ssh);
        Ok(())
    })
}

fn end(ssh: &mut Child) {
    let start = Instant::now();
    // The system keeps the number of a process until somebody waits for it, so this is still `ssh`.
    if matches!(ssh.try_wait(), Ok(None)) {
        let _ = kill_process(Pid::from_child(ssh), Signal::TERM);
    }
    while matches!(ssh.try_wait(), Ok(None)) && start.elapsed() < END {
        thread::sleep(LOOK);
    }
    let _ = ssh.kill();
    let _ = ssh.wait();
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn the_address_is_the_last_argument_and_never_an_option() {
        let host = Host::read(Path::new("ssh://anna@db:2222")).unwrap().unwrap();
        let (folder, mut route) = (Path::new("/tmp/x"), Route::new(host, 7600));
        let all = arguments(folder, &route, false, true).unwrap();
        let end = ["-L", "/tmp/x/honk.sock:127.0.0.1:7600", "-p", "2222", "--", "anna@db"];
        assert_eq!(all[all.len() - 6..], end);
        assert!(all.contains(&"BatchMode=yes".into()) && all.contains(&NEW.into()));
        for option in ["NoHostAuthenticationForLocalhost=no", "VerifyHostKeyDNS=no"] {
            assert!(all.contains(&option.into()), "{option}");
        }
        let all = arguments(folder, &route, true, false).unwrap();
        assert!(all.contains(&"StrictHostKeyChecking=ask".into()) && !all.contains(&NEW.into()));
        route = Route { to: "::1".into(), key: Some("/home/a%b/key".into()), ..route };
        let all = arguments(folder, &route, false, true).unwrap();
        let end = ["-i", "/home/a%%b/key", "-p", "2222", "--", "anna@db"];
        assert_eq!(all[all.len() - 6..], end);
        assert!(all.contains(&"/tmp/x/honk.sock:[::1]:7600".into()));
        assert!(!all.contains(&"-F".into()));
        route.settings = false;
        let all = arguments(folder, &route, false, true).unwrap();
        assert!(all.windows(2).any(|two| two == ["-F", "none"]));
        for wrong in ["key", "/home/${HOME}/key"] {
            route.key = Some(wrong.into());
            assert!(arguments(folder, &route, false, true).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_folder_with_a_meaning_for_ssh_is_refused() {
        for wrong in ["tmp", "/tmp/a:b", "/tmp/%h", "/tmp/${HOME}", "/tmp/a b", "/tmp/a\\b"] {
            assert!(check_folder(Path::new(wrong)).is_err(), "{wrong}");
        }
        assert!(check_folder(Path::new("/var/folders/x_1/T/")).is_ok());
    }
}
