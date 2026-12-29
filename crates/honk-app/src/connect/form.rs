//! The fields for a connection: the server, the token, and `ssh` when it is necessary.

use std::fs::File;
use std::io::Read;
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};

use eframe::egui::{Key, Response, RichText, TextEdit, Ui, text_edit::TextEditState};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use crate::cloud::{LOCAL, Net, Place, Proxy, Secrets, Ssh};
use crate::google::Google;
use crate::label::Label;
use crate::theme::palette;
use crate::ui::{Look, button, icon_button, problem};

pub const WIDTH: f32 = 420.0;
const PORT: u16 = 7600;
const SSH_PORT: u16 = 22;
const PORT_WIDTH: f32 = 70.0;
/// A token never needs more. A text that grows would leave copies of its parts in the memory.
const LONGEST_TOKEN: usize = 256;
const LONGEST_SECRET: usize = 512;
const LONGEST_PROXY: usize = 1000;
/// A file with a token can have a few more words in it.
const MOST_FILE: u64 = 64 << 10;
const TOKEN_START: &str = "hnk_";
const LAST_TIME: &str =
    "This connection has no saved token yet. Give it one last time, and the app keeps it.";

pub struct Form {
    host: String,
    port: String,
    token: Zeroizing<String>,
    has_ssh: bool,
    ssh_host: String,
    ssh_port: String,
    ssh_user: String,
    key: Option<PathBuf>,
    /// How to reach the computer of `ssh`, and the fields of each way.
    tunnel: Tunnel,
    google: Google,
    command: String,
    secret: Zeroizing<String>,
    cert: Option<PathBuf>,
    /// The place from before, with the certificate that its server had.
    old: Option<Place>,
    pub label: Label,
    /// The app saves the token and the password.
    pub keeps: bool,
    pub note: Option<String>,
    file_error: Option<String>,
    has_focus: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: PORT.to_string(),
            token: Zeroizing::new(String::with_capacity(4 * LONGEST_TOKEN)),
            has_ssh: false,
            ssh_host: String::new(),
            ssh_port: SSH_PORT.to_string(),
            ssh_user: String::new(),
            key: None,
            tunnel: Tunnel::None,
            google: Google::default(),
            command: String::new(),
            secret: Zeroizing::new(String::with_capacity(4 * LONGEST_SECRET)),
            cert: None,
            old: None,
            label: Label::default(),
            keeps: true,
            note: None,
            file_error: None,
            has_focus: false,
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
        let (ssh, key, to) = place.way();
        // The computer of `ssh` itself needs no second name.
        if ssh.is_none() || to != LOCAL {
            to.clone_into(&mut form.host);
        }
        form.port = place.port.to_string();
        if let Some(ssh) = ssh {
            form.has_ssh = true;
            let parts = SshParts::of(ssh);
            form.ssh_host = parts.host;
            form.ssh_user = parts.user;
            form.ssh_port = parts.port;
        }
        form.key = key.map(Into::into);
        match place.proxy().cloned() {
            Some(Proxy::Google(google)) => (form.tunnel, form.google) = (Tunnel::Google, google),
            Some(Proxy::Command(command)) => {
                (form.tunnel, form.command) = (Tunnel::Command, command);
            }
            None => {}
        }
        form.cert.clone_from(&place.cert);
        match secrets {
            Some(Secrets { token, ssh }) => {
                form.token.push_str(&token);
                form.secret.push_str(&ssh);
            }
            None => form.note = Some(LAST_TIME.into()),
        }
        form
    }

    /// Returns `true` when the person pressed Enter.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui);
        let muted = |text: &str| RichText::new(text).color(p.muted);
        if let Some(note) = &self.note {
            ui.label(note);
            ui.add_space(6.0);
        }
        let mut enter = false;
        let has_focus = std::mem::replace(&mut self.has_focus, true);
        let mut field = |ui: &mut Ui, name: &str, input: TextEdit<'_>, width: f32| {
            ui.vertical(|ui| {
                let label = ui.label(muted(name));
                // The list of the key ring comes later, above the fields. Without a name, the field loses the focus
                // then.
                let input = input.id_salt(name).desired_width(width);
                let response = ui.add(input).labelled_by(label.id);
                enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                response
            })
            .inner
        };
        let hint = if self.has_ssh { "the computer of SSH" } else { "db.example.com" };
        let (host, port, left) = (&mut self.host, &mut self.port, WIDTH - PORT_WIDTH - 16.0);
        let host = ui
            .horizontal(|ui| {
                let host = field(ui, "Host", TextEdit::singleline(host).hint_text(hint), left);
                field(ui, "Port", TextEdit::singleline(port), PORT_WIDTH);
                host
            })
            .inner;
        ui.add_space(4.0);
        let input = TextEdit::singleline(&mut *self.token)
            .password(true)
            .char_limit(LONGEST_TOKEN)
            .hint_text("hnk_…");
        let token = field(ui, "Token", input, WIDTH);
        forget(ui, &token);
        if !has_focus {
            // One that is known needs only its token.
            let first = if self.note.is_some() { token } else { host };
            first.request_focus();
        }
        ui.horizontal_wrapped(|ui| {
            if button(ui, icon::FILE, "Use a file with the token", Look::Quiet).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.file_error = None;
                match token_of_file(&path) {
                    Ok(token) => {
                        self.token.clear();
                        self.token.push_str(&token);
                    }
                    Err(error) => self.file_error = Some(error),
                }
            }
            file(ui, "Certificate, optional", "Certificate", &mut self.cert);
        });
        if let Some(error) = &self.file_error {
            problem(ui, error);
        }
        ui.add_space(6.0);
        ui.checkbox(&mut self.has_ssh, "Connect through SSH");
        if self.has_ssh {
            let (host, port) = (&mut self.ssh_host, &mut self.ssh_port);
            ui.horizontal(|ui| {
                let input = TextEdit::singleline(host).hint_text("server.example.com");
                field(ui, "SSH host", input, left);
                field(ui, "SSH port", TextEdit::singleline(port), PORT_WIDTH);
            });
            let (user, secret) = (&mut self.ssh_user, &mut self.secret);
            let half = (WIDTH - 16.0) / 2.0;
            let name = if self.key.is_some() { "Passphrase of the key" } else { "SSH password" };
            ui.horizontal(|ui| {
                field(ui, "SSH user", TextEdit::singleline(user).hint_text("anna"), half);
                let input = TextEdit::singleline(&mut **secret)
                    .password(true)
                    .char_limit(LONGEST_SECRET)
                    .hint_text("only if it needs one");
                let secret = field(ui, name, input, half);
                forget(ui, &secret);
            });
            file(ui, "Choose a private key", "Private key", &mut self.key);
            ui.label(muted("Way to this computer"));
            ui.horizontal_wrapped(|ui| {
                for (tunnel, name) in [
                    (Tunnel::None, "Direct"),
                    (Tunnel::Google, "Google Cloud tunnel"),
                    (Tunnel::Command, "Own program"),
                ] {
                    ui.radio_value(&mut self.tunnel, tunnel, name);
                }
            });
            match self.tunnel {
                Tunnel::None => {}
                Tunnel::Google => {
                    let Google { project, zone } = &mut self.google;
                    ui.horizontal(|ui| {
                        let input = TextEdit::singleline(project).hint_text("my-project");
                        field(ui, "Google Cloud project", input, half);
                        let input = TextEdit::singleline(zone).hint_text("us-central1-a");
                        field(ui, "Zone", input, half);
                    });
                    let text = "Above, write the name of the machine in Google Cloud. This needs Google's program \
                                gcloud, with your account.";
                    ui.label(muted(text));
                }
                Tunnel::Command => {
                    let input = TextEdit::singleline(&mut self.command)
                        .char_limit(LONGEST_PROXY)
                        .hint_text("the same as ProxyCommand of ssh");
                    field(ui, "Command", input, WIDTH);
                }
            }
        }
        ui.add_space(4.0);
        ui.checkbox(&mut self.keeps, "Save the token and the password on this computer");
        ui.add_space(6.0);
        enter | self.label.edit(ui, WIDTH, false)
    }

    /// What the person wrote. The program checks the address again, before `ssh` gets it.
    pub fn place(&self) -> Result<(Place, Secrets), &'static str> {
        self.label.check()?;
        // The app or `ssh` would ask the network for a computer with this name.
        if is_token(&self.host) || is_token(&self.ssh_host) || is_token(&self.ssh_user) {
            return Err(
                "The text of the host is a token. Paste it under Token, and write the address of the computer, for \
                 example db.example.com.",
            );
        }
        let host = self.host.trim();
        let host = ["ssh://", "https://", "http://", "tcp://"]
            .iter()
            .find_map(|scheme| host.strip_prefix(scheme))
            .unwrap_or(host)
            .trim_end_matches('/');
        if host.contains('@') {
            return Err(
                "The host of the database has no user. For an address like anna@db.example.com, select Connect \
                 through SSH and write it there.",
            );
        }
        let is_v6 = host.trim_matches(['[', ']']).parse::<Ipv6Addr>().is_ok();
        let host = if is_v6 { host.trim_matches(['[', ']']) } else { host };
        if !is_v6 && host.contains(':') {
            return Err("Write the port of the database under Port.");
        }
        let host = match host {
            "" if self.has_ssh => LOCAL,
            "localhost" if self.has_ssh => LOCAL,
            "" => return Err("Write the host of the database, for example db.example.com."),
            host if is_address(host) => host,
            _ => return Err("Write the host as a name or an address, for example db.example.com."),
        };
        let port = port(&self.port).ok_or("The port is a number from 1 to 65535.")?;
        let ssh = if self.has_ssh { Some(self.ssh()?) } else { None };
        let place = Place {
            host: host.to_owned(),
            port,
            cert: self.cert.clone(),
            login: None,
            net: Some(Net { ssh, proof: None }),
        };
        // The certificate belongs to this server only.
        let old = self.old.as_ref().filter(|old| {
            old.way().0 == place.way().0 && old.way().2 == place.way().2 && old.port == port
        });
        let proof = old.and_then(|old| old.proof()).map(str::to_owned);
        let place = place.with_proof(proof);
        let Some(token) = token_in(&self.token) else {
            return Err("Paste a token, or read it from a file.");
        };
        let ssh = if self.has_ssh { self.secret.as_str() } else { "" };
        Ok((place, Secrets { token, ssh: Zeroizing::new(ssh.to_owned()) }))
    }

    fn ssh(&self) -> Result<Ssh, &'static str> {
        const WRONG: &str =
            "Write the SSH host as a name or an address, for example server.example.com.";
        let text = self.ssh_host.trim();
        let text = text.strip_prefix("ssh://").unwrap_or(text).trim_end_matches('/');
        // A person can also write all in one field, as for the program `ssh`.
        let mut parts = SshParts::of(text);
        if !self.ssh_user.trim().is_empty() && parts.user.is_empty() {
            self.ssh_user.trim().clone_into(&mut parts.user);
        }
        if parts.port == SSH_PORT.to_string() {
            self.ssh_port.trim().clone_into(&mut parts.port);
        }
        let port = port(&parts.port).ok_or("The port of SSH is a number from 1 to 65535.")?;
        if parts.host.is_empty() {
            return Err(WRONG);
        }
        let mut host =
            if parts.host.contains(':') { format!("[{}]", parts.host) } else { parts.host };
        if !parts.user.is_empty() {
            host = format!("{}@{host}", parts.user);
        }
        // Without a port, `ssh` takes the one of its own settings, or 22.
        if port != SSH_PORT {
            host = format!("{host}:{port}");
        }
        if !is_address(&host) {
            return Err(WRONG);
        }
        let proxy = match self.tunnel {
            Tunnel::None => None,
            Tunnel::Google => {
                let Google { project, zone } = &self.google;
                let (project, zone) = (project.trim().to_owned(), zone.trim().to_owned());
                Some(Proxy::Google(Google { project, zone }))
            }
            Tunnel::Command => Some(Proxy::Command(self.command.trim().to_owned())),
        };
        if !proxy.as_ref().is_none_or(is_proxy) {
            return Err(match self.tunnel {
                Tunnel::Google => {
                    "Write the ID of the Google Cloud project, and the zone of the machine."
                }
                _ => "Write the command in one line, and without a token.",
            });
        }
        Ok(Ssh { host, key: self.key.clone(), proxy })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tunnel {
    None,
    Google,
    Command,
}

/// `anna@db.example.com:2222` in its parts.
struct SshParts {
    user: String,
    host: String,
    port: String,
}

impl SshParts {
    fn of(text: &str) -> Self {
        let (user, rest) = text.rsplit_once('@').unwrap_or(("", text));
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port),
            _ => (rest, "22"),
        };
        let host = host.trim_matches(['[', ']']);
        Self { user: user.into(), host: host.into(), port: port.into() }
    }
}

fn port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|port| *port > 0)
}

/// The token of a text, which can have other words around it.
fn token_in(text: &str) -> Option<Zeroizing<String>> {
    let is_good = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let token = match text.find(TOKEN_START) {
        Some(at) => text[at..].split(|c| !is_good(c)).next().unwrap_or_default(),
        None => text.trim(),
    };
    (!token.is_empty()).then(|| Zeroizing::new(token.to_owned()))
}

fn token_of_file(path: &Path) -> Result<Zeroizing<String>, String> {
    let mut text = Zeroizing::new(String::new());
    let read = File::open(path).and_then(|file| file.take(MOST_FILE).read_to_string(&mut text));
    read.map_err(|error| format!("Cannot read {}: {error}.", path.display()))?;
    let token = token_in(&text).filter(|token| is_token(token) && token.len() <= LONGEST_TOKEN);
    token.ok_or_else(|| format!("{} has no token of honk serve.", path.display()))
}

/// Undo would keep a copy of the secret.
pub fn forget(ui: &Ui, field: &Response) {
    if let Some(mut state) = TextEditState::load(ui.ctx(), field.id) {
        state.clear_undoer();
        state.store(ui.ctx(), field.id);
    }
}

/// Whether a text has a token of `honk serve` in it, also only the start of one.
pub fn is_token(text: &str) -> bool {
    text.contains(TOKEN_START)
}

/// Whether `ssh` can get this text as an address and not as an option.
pub fn is_address(host: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "@.-_:[]".contains(c);
    !host.is_empty() && !host.starts_with('-') && host.chars().all(is_plain)
}

/// Whether `ssh` can get this text as one command.
pub fn is_proxy(proxy: &Proxy) -> bool {
    match proxy {
        Proxy::Google(google) => google.is_possible(),
        Proxy::Command(text) => {
            !text.is_empty()
                && text.len() <= LONGEST_PROXY
                && !text.contains(char::is_control)
                && !is_token(text)
        }
    }
}

/// Selects a file, or shows the one that is there.
fn file(ui: &mut Ui, choose: &str, name: &str, path: &mut Option<PathBuf>) {
    ui.horizontal(|ui| match path {
        None => {
            if button(ui, icon::FILE, choose, Look::Quiet).clicked() {
                *path = rfd::FileDialog::new().pick_file();
            }
        }
        Some(file) => {
            let short = file.file_name().unwrap_or_default().to_string_lossy();
            ui.label(format!("{name}: {short}")).on_hover_text(file.display().to_string());
            if icon_button(ui, icon::X, &format!("Without {}", name.to_lowercase())).clicked() {
                *path = None;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn form(host: &str, ssh: Option<(&str, &str, &str)>) -> Form {
        let mut form = Form { host: host.into(), ..Form::default() };
        form.token.push_str("export TOKEN=\"hnk_a_b1\" # mine");
        if let Some((user, host, port)) = ssh {
            form.has_ssh = true;
            (form.ssh_user, form.ssh_host, form.ssh_port) = (user.into(), host.into(), port.into());
        }
        form
    }

    /// Each place goes into the fields and comes back as it was.
    #[test]
    fn the_fields_keep_a_place() {
        let key = Some(PathBuf::from("/home/anna/.ssh/id"));
        for (ssh, host) in [
            (None, "db.example.com"),
            (None, "::1"),
            (Some("anna@db.example.com"), LOCAL),
            (Some("db"), LOCAL),
            (Some("anna@db.example.com:2222"), "10.0.0.7"),
            (Some("anna@[::1]:2222"), LOCAL),
            (Some("[fe80::1]"), LOCAL),
        ] {
            let google = Google { project: "shop".into(), zone: "us-central1-a".into() };
            let command = Some(Proxy::Command("nc -X 5 %h %p".into()));
            for (key, proof, proxy) in [
                (None, None, None),
                (key.clone(), Some("a".repeat(64)), None),
                (None, None, Some(Proxy::Google(google))),
                (None, None, command),
            ] {
                let ssh =
                    ssh.map(|ssh| Ssh { host: ssh.into(), key: key.clone(), proxy: proxy.clone() });
                let net = Some(Net { ssh, proof });
                let place = Place { host: host.into(), port: 7601, cert: None, login: None, net };
                let place = place.simplest();
                let secrets =
                    Secrets { token: "hnk_x".to_owned().into(), ssh: "word".to_owned().into() };
                let form = Form::of(&place, Label::default(), Some(secrets));
                let (back, secrets) = form.place().unwrap();
                let text = |place| serde_json::to_string(place).unwrap();
                assert_eq!(text(&back), text(&place));
                assert_eq!(secrets.token.as_str(), "hnk_x");
                assert_eq!(secrets.ssh.is_empty(), place.way().0.is_none());
            }
        }
    }

    #[test]
    fn a_person_writes_an_address_in_many_ways() {
        let ssh = |user, host, port| form("", Some((user, host, port))).place().unwrap().0;
        for place in [
            ssh("anna", "db.example.com", "2222"),
            ssh("", "anna@db.example.com:2222", "22"),
            ssh("", " ssh://anna@db.example.com:2222/ ", "22"),
            ssh("", "anna@db.example.com", "2222"),
        ] {
            assert_eq!(place.host, "anna@db.example.com:2222");
            assert!(place.net.is_none(), "0.4.0 can read it");
        }
        let direct = form("https://db.example.com/", None).place().unwrap();
        assert_eq!(
            (direct.0.address().as_str(), direct.1.token.as_str()),
            ("tcp://db.example.com", "hnk_a_b1")
        );
        for (host, ssh) in [
            ("", None),
            ("anna@db", None),
            ("db:7600", None),
            ("-oProxyCommand=x", None),
            ("hnk_secret", None),
            ("", Some(("", "", "22"))),
            ("", Some(("", "-oProxyCommand=x", "22"))),
            ("", Some(("", "db", "0"))),
            ("", Some(("a b", "db", "22"))),
            ("", Some(("", "hnk_secret", "22"))),
        ] {
            assert!(form(host, ssh).place().is_err(), "{host} {ssh:?}");
        }
    }

    /// Another server must not get the trust of the one from before.
    #[test]
    fn a_new_host_starts_without_the_old_certificate() {
        let net = Some(Net { ssh: None, proof: Some("a".repeat(64)) });
        let old = Place { host: "a.example".into(), port: 7600, cert: None, login: None, net };
        let secrets = Secrets { token: "hnk_x".to_owned().into(), ssh: String::new().into() };
        let mut form = Form::of(&old, Label::default(), Some(secrets));
        assert!(form.place().unwrap().0.proof().is_some());
        form.host = "b.example".into();
        assert!(form.place().unwrap().0.proof().is_none());
    }
}
