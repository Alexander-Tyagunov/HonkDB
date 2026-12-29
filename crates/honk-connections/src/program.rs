//! The start of another program without a window: `honk` beside the app, and the one of Google.

use std::path::Path;
use std::process::Command;

use crate::place::{Place, Proxy};

/// `DETACHED_PROCESS`: Windows opens no window for it, and it knows that nobody can answer a question.
#[cfg(windows)]
const NO_TERMINAL: u32 = 0x0000_0008;

/// `CREATE_NO_WINDOW`: the program and the ones that it starts share a terminal that nobody sees.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// `honk` beside the app. `path` is a full path.
pub fn quiet(path: &Path) -> Command {
    #[cfg(windows)]
    return with_flags(path, NO_TERMINAL);
    #[cfg(not(windows))]
    Command::new(path)
}

/// The program of Google. `gcloud.cmd` starts Python, and without a terminal, Windows would open a window for that.
pub fn hidden(path: &Path) -> Command {
    #[cfg(windows)]
    return with_flags(path, NO_WINDOW);
    #[cfg(not(windows))]
    Command::new(path)
}

#[cfg(windows)]
fn with_flags(path: &Path, flags: u32) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(path);
    command.creation_flags(flags);
    command
}

/// `honk app-link` for this place, and with `new_user` for a new user of its database. The token and the password are never in it.
pub fn app_link(
    honk: &Path,
    place: &Place,
    trust: Option<&str>,
    new_user: Option<&str>,
) -> Result<Command, String> {
    let mut command = quiet(honk);
    command.arg("app-link");
    if !place.is_here() {
        command.arg("--server-port").arg(place.port.to_string());
    }
    if let Some(login) = &place.login {
        command.arg(format!("--login={login}"));
    }
    if let Some(cert) = &place.cert {
        command.arg("--server-cert").arg(cert);
    }
    let (ssh, key, to) = place.way();
    if ssh.is_some() && place.login.is_none() {
        command.arg(format!("--to={to}"));
    }
    if let Some(key) = key {
        command.arg("--ssh-key").arg(key);
    }
    if ssh.is_some() && place.login.is_none() && place.has_settings() {
        command.arg("--ssh-settings");
    }
    let proxy = match place.proxy() {
        Some(Proxy::Google(google)) => Some(google.command()?),
        Some(Proxy::Command(command)) => Some(command.clone()),
        None => None,
    };
    let alias = place.alias();
    if matches!(place.proxy(), Some(Proxy::Google(_))) {
        // `ssh` starts it, with these variables.
        command.envs(crate::google::QUICK);
    }
    if place.proves_computer() {
        command.arg("--takes-new-computer");
    }
    for (name, value) in [
        ("known", place.proof()),
        ("trust", trust),
        ("ssh-proxy", proxy.as_deref()),
        ("ssh-alias", alias.as_deref()),
        ("add-user", new_user),
    ] {
        if let Some(value) = value {
            command.arg(format!("--{name}={value}"));
        }
    }
    command.arg("--").arg(place.address());
    Ok(command)
}
