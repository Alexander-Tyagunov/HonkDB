//! What a person gives for a connection: the server, the token, and `ssh` when it is necessary. [`super::fields`] shows
//! it.

use std::path::PathBuf;

use zeroize::Zeroizing;

use super::tunnel::Picker;
use crate::cloud::Wanted;
use crate::connections::access::user;
use crate::connections::fields::{Fields, PORT, SSH_PORT, SshFields, token_in};
use crate::connections::google::{Google, Machine};
use crate::connections::{Place, Proxy, Secrets};
use crate::label::Label;

pub const WIDTH: f32 = 420.0;
/// A token never needs more. A text that grows would leave copies of its parts in the memory.
pub const LONGEST_TOKEN: usize = 256;
pub const LONGEST_SECRET: usize = 512;
/// The computer of `ssh` itself.
pub const HERE: &str = "localhost";
const LAST_TIME: &str =
    "This connection has no saved token yet. Give it one last time, and the app keeps it.";

pub struct Form {
    pub(super) host: String,
    pub(super) port: String,
    pub(super) token: Zeroizing<String>,
    pub(super) ssh_host: String,
    pub(super) ssh_port: String,
    pub(super) ssh_user: String,
    pub(super) key: Option<PathBuf>,
    /// The keys on this computer, after the first look.
    pub(super) keys: Option<Vec<PathBuf>>,
    /// Nobody knows the host from the last try.
    pub is_unknown: bool,
    /// `None` until the person selects one.
    pub way: Option<Way>,
    /// The way before the person went back to the choice.
    last: Option<Way>,
    /// The program of the person that carries the bytes, as `ProxyCommand` of `ssh`.
    pub(super) command: String,
    /// For the tunnel of Google Cloud, with the machine in the place of the SSH host.
    pub(super) google: Google,
    pub(super) machine: String,
    pub(super) picker: Picker,
    /// The person writes the names of the machine, and does not sign in for a list.
    pub(super) by_hand: bool,
    /// Shows what most people do not need.
    pub is_open: bool,
    /// The name of a user that the server adds. It stays the same, because the person sees it before the click.
    pub(super) new_user: Option<String>,
    /// The SSH host of a connection from version 0.4.0, for which `ssh` reads its settings files. This stays only for
    /// the same host. A new connection never uses them.
    pub(super) kept: Option<String>,
    pub secret: Zeroizing<String>,
    pub(super) cert: Option<PathBuf>,
    /// The place from before, with the certificate that its server had.
    pub old: Option<Place>,
    pub label: Label,
    /// The app saves the token and the password.
    pub keeps: bool,
    pub note: Option<String>,
    pub(super) file_error: Option<String>,
    pub(super) has_focus: bool,
    /// The server cannot make a token, so the person goes to its field.
    pub wants_token: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: PORT.to_string(),
            token: Zeroizing::new(String::with_capacity(4 * LONGEST_TOKEN)),
            ssh_host: String::new(),
            ssh_port: SSH_PORT.to_string(),
            ssh_user: String::new(),
            key: None,
            keys: None,
            is_unknown: false,
            way: None,
            last: None,
            command: String::new(),
            google: Google::default(),
            machine: String::new(),
            picker: Picker::default(),
            by_hand: false,
            is_open: false,
            new_user: None,
            kept: None,
            secret: Zeroizing::new(String::with_capacity(4 * LONGEST_SECRET)),
            cert: None,
            old: None,
            label: Label::default(),
            keeps: true,
            note: None,
            file_error: None,
            has_focus: false,
            wants_token: false,
        }
    }
}

impl Form {
    pub fn with_label(label: Label) -> Self {
        Self { label, ..Self::default() }
    }

    /// The fields of a place that the app knows, with its secrets when they are saved.
    pub fn of(place: &Place, label: Label, secrets: Option<Secrets>) -> Self {
        let mut form = Self { label, old: Some(place.clone()), ..Self::default() };
        let Fields { host, port, ssh } = Fields::of(place);
        (form.host, form.port) = (host, port);
        form.way = Some(Way::Address);
        if let Some(ssh) = ssh {
            form.way = Some(Way::Ssh);
            if form.host.is_empty() {
                form.host = HERE.to_owned();
            }
            (form.ssh_host, form.ssh_port, form.ssh_user) = (ssh.host, ssh.port, ssh.user);
            form.key = ssh.key;
            match ssh.proxy {
                Some(Proxy::Google(google)) => {
                    (form.way, form.google) = (Some(Way::Google), google);
                    form.machine = std::mem::take(&mut form.ssh_host);
                }
                Some(Proxy::Command(command)) => {
                    (form.way, form.command) = (Some(Way::Command), command);
                }
                None => {}
            }
            form.kept = ssh.settings.then(|| form.ssh_host.clone());
        }
        form.last = form.way;
        form.cert.clone_from(&place.cert);
        match secrets {
            Some(Secrets { token, ssh }) => {
                form.token.push_str(&token);
                form.secret.push_str(&ssh);
            }
            None => {
                form.note = Some(LAST_TIME.into());
                form.is_open = true;
            }
        }
        form
    }

    /// Another way to the server. What the person wrote stays, and the first address is the one of the computer.
    pub fn select(&mut self, way: Way) {
        let (old, new) = (self.last.is_some_and(Way::has_ssh), way.has_ssh());
        if old && !new && self.host == HERE {
            self.host = std::mem::take(&mut self.ssh_host);
        } else if new && !old && (self.ssh_host.is_empty() || self.host.is_empty()) {
            let host = std::mem::replace(&mut self.host, HERE.to_owned());
            if self.ssh_host.is_empty() {
                self.ssh_host = host;
            }
        }
        (self.way, self.last, self.has_focus) = (Some(way), Some(way), false);
    }

    pub fn has_ssh(&self) -> bool {
        self.way.is_some_and(Way::has_ssh)
    }

    /// What the person has to do next. `None` when it can connect.
    pub fn missing(&self) -> Option<&'static str> {
        let is_empty = |text: &str| text.trim().is_empty();
        Some(match self.way {
            None => "Select how you reach your database.",
            Some(Way::Address) if is_empty(&self.host) => "Write the host.",
            Some(Way::Address) if is_empty(&self.token) => "Paste a token, or read it from a file.",
            Some(Way::Google)
                if !is_empty(&self.machine) && (self.by_hand || !self.picker.is_open()) =>
            {
                return None;
            }
            Some(Way::Google) if self.by_hand => "Write the name of the machine.",
            Some(Way::Google) if self.picker.has_list() => "Select your server above.",
            Some(Way::Google) if self.picker.is_looking() => "Your servers appear above.",
            Some(Way::Google) if self.picker.needs_program() => {
                "Install Google's program, and then look again."
            }
            Some(Way::Google) => "Sign in with Google and select your server.",
            Some(Way::Command) if is_empty(&self.command) => "Write the command.",
            Some(Way::Ssh | Way::Command) if is_empty(&self.ssh_host) => "Write the SSH host.",
            _ => return None,
        })
    }

    /// The name of the new user, when the server must make a token first.
    pub fn makes(&mut self) -> Option<String> {
        if !self.has_ssh() || !self.token.trim().is_empty() {
            return None;
        }
        Some(self.new_user.get_or_insert_with(user).clone())
    }

    /// Before the work starts. Without a name, the connection gets the one of its machine.
    pub fn complete(&mut self) {
        if self.way == Some(Way::Google) && self.label.name.trim().is_empty() {
            self.machine.trim().clone_into(&mut self.label.name);
        }
    }

    /// Takes what a try found out before it failed, so that the next one does not do it again.
    pub fn learn(&mut self, wanted: &Wanted) {
        self.token.clear();
        self.token.push_str(&wanted.secrets.token);
        if let Some(ssh) = Fields::of(&wanted.place).ssh {
            (self.ssh_user, self.key) = (ssh.user, ssh.key);
        }
    }

    /// What the person wrote. The program checks the address again, before `ssh` gets it.
    pub fn place(&self) -> Result<(Place, Secrets), &'static str> {
        self.label.check()?;
        if let Some(missing) = self.missing() {
            return Err(missing);
        }
        let place = self.fields().place(self.old.as_ref(), self.cert.clone())?;
        let token = match token_in(&self.token) {
            Some(token) => token,
            // The owner of a server gets one there, see [`super::access`].
            None if self.has_ssh() => Zeroizing::default(),
            None => return Err("Paste a token, or read it from a file."),
        };
        let ssh = if self.has_ssh() { self.secret.as_str() } else { "" };
        Ok((place, Secrets { token, ssh: Zeroizing::new(ssh.to_owned()) }))
    }

    /// The machine for which Google must accept a key first, because the person gave no user or no key.
    pub fn new_machine(&self) -> Option<Machine> {
        let needs_key = self.ssh_user.trim().is_empty() || self.key.is_none();
        (self.way == Some(Way::Google) && needs_key)
            .then(|| Machine { name: self.machine.trim().into(), google: self.trimmed() })
    }

    pub fn forget_secrets(&mut self) {
        self.token.clear();
        self.secret.clear();
    }

    fn trimmed(&self) -> Google {
        let Google { project, zone } = &self.google;
        Google { project: project.trim().into(), zone: zone.trim().into() }
    }

    fn fields(&self) -> Fields {
        let is_google = self.way == Some(Way::Google);
        let ssh = self.has_ssh().then(|| SshFields {
            host: if is_google { self.machine.clone() } else { self.ssh_host.clone() },
            port: self.ssh_port.clone(),
            user: self.ssh_user.clone(),
            key: self.key.clone(),
            proxy: match self.way {
                Some(Way::Google) => Some(Proxy::Google(self.google.clone())),
                Some(Way::Command) => Some(Proxy::Command(self.command.clone())),
                _ => None,
            },
            settings: !is_google && self.kept.as_deref() == Some(self.ssh_host.trim()),
        });
        Fields { host: self.host.clone(), port: self.port.clone(), ssh }
    }
}

/// How the person reaches the server.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Address,
    Ssh,
    Google,
    Command,
}

impl Way {
    fn has_ssh(self) -> bool {
        self != Self::Address
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::connections::{Net, Ssh};

    /// The rules for the texts have their own tests, see [`crate::connections::fields`].
    #[test]
    fn the_form_keeps_a_place_and_its_secrets() {
        let google = Google { project: "shop".into(), zone: "us-central1-a".into() };
        for proxy in [Proxy::Google(google), Proxy::Command("nc -X 5 %h %p".into())] {
            let key = Some(PathBuf::from("/home/anna/.ssh/id"));
            let ssh = Some(Ssh {
                host: "anna@db.example.com:2222".into(),
                key,
                proxy: Some(proxy),
                settings: Some(false),
            });
            let net = Some(Net { ssh, proof: Some("a".repeat(64)) });
            let place = Place { host: "10.0.0.7".into(), port: 7601, cert: None, login: None, net };
            let secrets =
                Secrets { token: "hnk_x".to_owned().into(), ssh: "word".to_owned().into() };
            let mut form = Form::of(&place, Label::default(), Some(secrets));
            let (back, secrets) = form.place().unwrap();
            let text = |place| serde_json::to_string(place).unwrap();
            assert_eq!(text(&back), text(&place));
            assert_eq!((secrets.token.as_str(), secrets.ssh.as_str()), ("hnk_x", "word"));
            // The password of `ssh` does not go to a server without it.
            form.way = Some(Way::Address);
            assert!(form.place().unwrap().1.ssh.is_empty());
        }
    }
}
