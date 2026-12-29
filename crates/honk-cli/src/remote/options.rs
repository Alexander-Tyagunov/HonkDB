//! What each way to start `ssh` has in common.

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

/// Who answers when `ssh` asks for a password or for the key of a new computer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Questions {
    /// The person at the terminal, when there is one.
    Terminal,
    /// Nobody. The desktop app has no place for them, also when a terminal started it.
    Never,
}
