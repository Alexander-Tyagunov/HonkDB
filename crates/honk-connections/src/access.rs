//! The command that gives this computer access to a database on a server, for the owner of the server.

/// The part of an error of the server when the time of a token is over, or somebody removed it.
pub const TOKEN_ENDED: &str = "does not accept this token";
/// The new user of the database ends after this time.
pub const DAYS: u32 = 90;
/// What changes at Google before the first connection with its tunnel.
pub const GOOGLE_KEY: &str = "Google accepts an SSH key of this computer for your account or project. When this \
                              computer has none, Google's program makes one, without a passphrase. A key of the \
                              project opens each machine there that takes the keys of the project.";
/// The file of the package for Ubuntu and Debian.
const DATABASE: &str = "/var/lib/honkdb/main.honk";

/// The command for the shell of the server. `has_password` when the input has the password of the person first.
///
/// Only the user `honkdb` can read the database, and `env` leaves the home folder of the person, which that user cannot
/// open. No sign here has a meaning for a shell when [`is_user`] accepts the name.
pub fn words(name: &str, is_root: bool, has_password: bool) -> String {
    let start = match (is_root, has_password) {
        // A server where only `root` signs in often has no `sudo`.
        (true, _) => "runuser -u honkdb --",
        (_, true) => "sudo -S -p: -u honkdb",
        _ => "sudo -n -u honkdb",
    };
    format!("{start} env -C / honk user add {DATABASE} {name} --role write --days {DAYS}")
}

/// Whether [`words`] can take this name.
pub fn is_user(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    (1..=40).contains(&name.len()) && !name.starts_with('-') && name.chars().all(is_plain)
}

/// A name for the user of this computer that no other user has.
pub fn user() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::process::{Command, Stdio};
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        let output = Command::new("/bin/hostname").stdin(Stdio::null()).output().ok();
        output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let name = name.unwrap_or_default().to_ascii_lowercase();
    let name = name.trim().split('.').next().unwrap_or_default();
    let name: String =
        name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(30).collect();
    let name = name.trim_matches('-');
    let name = if name.is_empty() { "desktop" } else { name };
    format!("{name}-{:04x}", RandomState::new().hash_one(0) & 0xffff)
}

/// What the owner can do about an error of [`words`].
pub fn advice(text: &str) -> Option<&'static str> {
    let has = |part: &str| text.contains(part);
    if has("unknown user")
        || has("user honkdb does not exist")
        || has("honk") && has("No such file")
    {
        return Some(
            "HonkDB is not on this server, or not from its package for Ubuntu and Debian. Then the app cannot make a \
             token there.",
        );
    }
    let is_refused = has("sudo:") || has("not in the sudoers") || has("not allowed to execute");
    is_refused.then_some(
        "Your account may not manage this server, so the app cannot make a token there. Ask the person who runs it \
         for a token.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_begin_another_command() {
        for wrong in ["", "-x", "a b", "a;b", "a@b", "$(x)", "a\nb", "a/b", "ä", &"a".repeat(41)] {
            assert!(!is_user(wrong), "{wrong}");
        }
        assert!(is_user(&user()));
        for (is_root, has_password) in [(false, false), (false, true), (true, false)] {
            let words = words("anna-1", is_root, has_password);
            assert!(words.chars().all(|c| c.is_ascii_alphanumeric() || " -./:".contains(c)));
        }
    }

    #[test]
    fn an_error_says_what_the_owner_can_do() {
        for (text, part) in [
            ("sudo: a password is required", "may not manage"),
            ("sudo: unknown user honkdb", "is not on this server"),
            ("env: 'honk': No such file or directory", "is not on this server"),
        ] {
            assert!(advice(text).is_some_and(|advice| advice.contains(part)), "{text}");
        }
        assert_eq!(advice("The network is down"), None);
    }
}
