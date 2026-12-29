//! What each way to start `ssh` has in common.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use super::host::Host;

pub const LOCAL: &str = "127.0.0.1";

/// The settings that the configuration of the person must not change. The first value counts for `ssh`,
/// and the command line comes first.
///
/// - The key of the other computer is always checked, and only the person can trust a new one.
/// - Another `ssh` must not carry this connection, or it would stay after our end.
/// - The other computer gets no agent, no screen and no ticket, and starts nothing here or there.
/// - Only this user can open the socket. `ssh` ends when it cannot make it, or when the line is dead.
pub const FIXED: [&str; 17] = [
    "NoHostAuthenticationForLocalhost=no",
    "VerifyHostKeyDNS=no",
    "ControlMaster=no",
    "ControlPath=none",
    "ForwardAgent=no",
    "ForwardX11=no",
    "Tunnel=no",
    "GSSAPIDelegateCredentials=no",
    "PermitLocalCommand=no",
    "RemoteCommand=none",
    "StreamLocalBindMask=0177",
    "StreamLocalBindUnlink=no",
    "ExitOnForwardFailure=yes",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "RequestTTY=no",
    "EscapeChar=none",
];
/// Versions before 8.7 do not know it. Then a configuration cannot have it either.
pub const NEW: &str = "ForkAfterAuthentication=no";

/// Without a terminal, nobody can look at the key of a new computer or type a password.
pub fn answers(has_terminal: bool) -> &'static [&'static str] {
    if has_terminal {
        &["StrictHostKeyChecking=ask"]
    } else {
        &["StrictHostKeyChecking=yes", "BatchMode=yes"]
    }
}

/// `ssh` says this when the other computer did not take the person.
pub const REFUSED: &str = "Permission denied (";

/// With [`super::asks`], which answers each question one time.
pub const ASKS: [&str; 3] =
    ["StrictHostKeyChecking=ask", "BatchMode=no", "NumberOfPasswordPrompts=1"];

/// `ssh` then reads no settings file, also not the one of the system.
pub const NO_SETTINGS: [&str; 2] = ["-F", "none"];

/// Where `ssh` leads.
#[derive(Clone)]
pub struct Route {
    pub host: Host,
    /// The computer of the server, as the computer of `ssh` sees it.
    pub to: String,
    /// The port of the server.
    pub port: u16,
    pub key: Option<PathBuf>,
    /// The program that carries the bytes to the computer of `ssh`, as its option `ProxyCommand`.
    pub proxy: Option<String>,
    /// The name under which `ssh` remembers the key of the computer, in the place of its own.
    pub alias: Option<String>,
    /// `ssh` reads its settings files, such as `~/.ssh/config`. Without them, the name of the computer means only what
    /// the person wrote.
    pub settings: bool,
    /// The folder of [`super::asks::Asks`].
    pub asks: Option<PathBuf>,
}

impl Route {
    /// To a server on the computer of `ssh` itself.
    pub fn new(host: Host, port: u16) -> Self {
        Self {
            host,
            to: LOCAL.into(),
            port,
            key: None,
            proxy: None,
            alias: None,
            settings: true,
            asks: None,
        }
    }

    /// The place of the server for `-L` and `-W`.
    pub fn target(&self) -> String {
        let is_v6 = self.to.contains(':');
        let to = if is_v6 { format!("[{}]", self.to) } else { self.to.clone() };
        format!("{to}:{}", self.port)
    }

    /// The end of the arguments: the key, the port and the computer.
    pub fn end(&self) -> Result<Vec<OsString>> {
        let mut all: Vec<OsString> = Vec::new();
        if !self.settings {
            all.extend(NO_SETTINGS.map(Into::into));
        }
        if let Some(key) = &self.key {
            // The secret is then for the key. So no question of the other computer can come, with any words.
            all.extend(["-o".into(), "KbdInteractiveAuthentication=no".into()]);
            all.extend(["-o".into(), "IdentitiesOnly=yes".into(), "-i".into(), key_path(key)?]);
        }
        if let Some(proxy) = &self.proxy {
            // The rest of the option is one text for `ssh`, so only a new line could begin something else.
            ensure!(
                !proxy.contains(char::is_control),
                "the proxy command has a character that ssh cannot use"
            );
            all.extend(["-o".into(), format!("ProxyCommand={proxy}").into()]);
        }
        if let Some(alias) = &self.alias {
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "@.-_:+".contains(c);
            ensure!(alias.chars().all(is_plain), "this is not a name for a computer");
            all.extend(["-o".into(), format!("HostKeyAlias={alias}").into()]);
        }
        if let Some(port) = self.host.port {
            all.extend(["-p".into(), port.to_string().into()]);
        }
        all.extend(["--".into(), self.host.target().into()]);
        Ok(all)
    }
}

/// `ssh` replaces `%` and `${}` in the path of a key.
fn key_path(key: &Path) -> Result<OsString> {
    let text = key.to_str().context("the path of the SSH key is not UTF-8")?;
    ensure!(key.is_absolute(), "the path of the SSH key is not complete");
    ensure!(!text.contains("${"), "ssh cannot use a key with ${{ in its path");
    Ok(text.replace('%', "%%").into())
}

/// Who answers when `ssh` asks for a password or for the key of a new computer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Questions {
    /// The person at the terminal, when there is one.
    Terminal,
    /// Nobody. The desktop app has no place for them, also when a terminal started it.
    Never,
}
