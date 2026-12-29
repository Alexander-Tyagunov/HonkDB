//! The fields for a connection: the server, the token, and `ssh` when it is necessary.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{ComboBox, Key, Response, RichText, TextEdit, Ui, text_edit::TextEditState};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use super::tunnel::{Picker, WHERE};
use crate::connections::errors::UNKNOWN;
use crate::connections::fields::{Fields, PORT, SSH_PORT, SshFields, token_in};
use crate::connections::google::{Google, Machine};
use crate::connections::keys;
use crate::connections::place::{LONGEST_PROXY, is_token};
use crate::connections::{Place, Proxy, Secrets};
use crate::label::{Edited, Label};
use crate::theme::palette;
use crate::ui::{Look, button, icon_button, problem};

pub const WIDTH: f32 = 420.0;
const PORT_WIDTH: f32 = 70.0;
/// A token never needs more. A text that grows would leave copies of its parts in the memory.
const LONGEST_TOKEN: usize = 256;
const LONGEST_SECRET: usize = 512;
/// A file with a token can have a few more words in it.
const MOST_FILE: u64 = 64 << 10;
/// What a person can write in the field for a server.
const ADDRESS: &str = "203.0.113.10 or db.example.com";
/// The computer of `ssh` itself.
const HERE: &str = "localhost";
/// What the command of a person must do.
const COMMAND: &str = "A program that connects its input and output with the SSH host, the same as ProxyCommand of SSH. %h \
                       is the SSH host, and %p the port. For AWS, with the instance ID as the SSH host: aws ssm \
                       start-session --target %h --document-name AWS-StartSSHSession --parameters portNumber=%p. For Azure, az network bastion tunnel opens a port on this computer instead: select \
                       Direct, with localhost and that port.";
/// How a person gets a token.
const TOKENS: &str = "https://honkdb.com/docs/server#where-the-token-comes-from";
const BY_HAND: &str =
    "Shows the fields for the machine, the SSH user and key, the port of the database and a token.";
const KEEPS: &str = "Save the token and the password on this computer";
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
    /// The keys on this computer, after the first look.
    keys: Option<Vec<PathBuf>>,
    /// Nobody knows the host from the last try.
    pub is_unknown: bool,
    /// How `ssh` reaches its host.
    way: Way,
    /// The program of the person that carries the bytes, as `ProxyCommand` of `ssh`.
    command: String,
    /// For the tunnel of Google Cloud, with the machine in the place of the SSH host.
    google: Google,
    machine: String,
    picker: Picker,
    /// Shows the fields that the account fills in.
    by_hand: bool,
    /// The SSH host of a connection from version 0.4.0, for which `ssh` reads its settings files. This stays only for
    /// the same host. A new connection never uses them.
    kept: Option<String>,
    pub secret: Zeroizing<String>,
    cert: Option<PathBuf>,
    /// The place from before, with the certificate that its server had.
    pub old: Option<Place>,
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
            keys: None,
            is_unknown: false,
            way: Way::Direct,
            command: String::new(),
            google: Google::default(),
            machine: String::new(),
            picker: Picker::default(),
            by_hand: false,
            kept: None,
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
        let Fields { host, port, ssh } = Fields::of(place);
        (form.host, form.port) = (host, port);
        if let Some(ssh) = ssh {
            form.has_ssh = true;
            if form.host.is_empty() {
                form.host = HERE.to_owned();
            }
            (form.ssh_host, form.ssh_port, form.ssh_user) = (ssh.host, ssh.port, ssh.user);
            form.key = ssh.key;
            match ssh.proxy {
                Some(Proxy::Google(google)) => {
                    (form.way, form.google) = (Way::Google, google);
                    form.machine = std::mem::take(&mut form.ssh_host);
                }
                Some(Proxy::Command(command)) => (form.way, form.command) = (Way::Command, command),
                None => {}
            }
            form.kept = ssh.settings.then(|| form.ssh_host.clone());
        }
        form.cert.clone_from(&place.cert);
        match secrets {
            Some(Secrets { token, ssh }) => {
                form.token.push_str(&token);
                form.secret.push_str(&ssh);
            }
            None => {
                form.note = Some(LAST_TIME.into());
                form.by_hand = true;
            }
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
        let mut enter = self.label.edit(ui, WIDTH, false);
        ui.add_space(6.0);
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
        let left = WIDTH - PORT_WIDTH - 16.0;
        if ui.checkbox(&mut self.has_ssh, "Connect through SSH").changed() {
            self.move_host();
        }
        if self.has_ssh {
            let keys = self.keys.get_or_insert_with(keys::all);
            let half = (WIDTH - 16.0) / 2.0;
            ui.horizontal_wrapped(|ui| {
                for (way, name) in [
                    (Way::Direct, "Direct"),
                    (Way::Google, "Google Cloud tunnel"),
                    (Way::Command, "Custom tunnel command"),
                ] {
                    ui.radio_value(&mut self.way, way, name);
                }
            });
            if self.way != Way::Direct {
                ui.label(muted("Only for a server without a public address."));
            }
            if self.way == Way::Google {
                let current = Machine { name: self.machine.clone(), google: self.google.clone() };
                if let Some(machine) = self.picker.show(ui, &current) {
                    // The person can write another name for the connection at each time.
                    if self.label.name.is_empty() || self.label.name == self.machine {
                        self.label.name.clone_from(&machine.name);
                    }
                    (self.machine, self.google) = (machine.name, machine.google);
                }
                ui.checkbox(&mut self.by_hand, "Enter by hand").on_hover_text(BY_HAND);
            }
            if self.way == Way::Google && self.by_hand {
                let (machine, port) = (&mut self.machine, &mut self.ssh_port);
                ui.horizontal(|ui| {
                    let input = TextEdit::singleline(machine).hint_text("my-machine");
                    field(ui, "Name of the machine", input, left);
                    field(ui, "SSH port", TextEdit::singleline(port), PORT_WIDTH);
                });
                let Google { project, zone } = &mut self.google;
                ui.horizontal(|ui| {
                    let input = TextEdit::singleline(project).hint_text("my-project-123");
                    field(ui, "Project ID", input, half);
                    let input = TextEdit::singleline(zone).hint_text("us-central1-a");
                    field(ui, "Zone", input, half);
                });
                ui.label(muted(WHERE));
            } else if self.way != Way::Google {
                let (host, port) = (&mut self.ssh_host, &mut self.ssh_port);
                ui.horizontal(|ui| {
                    let input = TextEdit::singleline(host).hint_text(ADDRESS);
                    let host = field(ui, "SSH host", input, left);
                    self.is_unknown &= !host.changed();
                    field(ui, "SSH port", TextEdit::singleline(port), PORT_WIDTH);
                });
                if self.way == Way::Command {
                    let input = TextEdit::singleline(&mut self.command)
                        .char_limit(LONGEST_PROXY)
                        .hint_text("aws ssm start-session --target %h …");
                    field(ui, "Command", input, WIDTH);
                    ui.label(muted(COMMAND));
                }
            }
            if self.is_unknown {
                problem(ui, UNKNOWN);
            }
            if self.way != Way::Google || self.by_hand {
                let (user, secret) = (&mut self.ssh_user, &mut self.secret);
                let name =
                    if self.key.is_some() { "Passphrase of the key" } else { "SSH password" };
                ui.horizontal(|ui| {
                    let hint = if self.way == Way::Google { "optional" } else { "anna" };
                    field(ui, "SSH user", TextEdit::singleline(user).hint_text(hint), half);
                    let input = TextEdit::singleline(&mut **secret)
                        .password(true)
                        .char_limit(LONGEST_SECRET)
                        .hint_text("only if it needs one");
                    let secret = field(ui, name, input, half);
                    forget(ui, &secret);
                });
                show_keys(ui, keys, &mut self.key, self.way == Way::Google);
            }
        }
        if self.is_simple() {
            ui.add_space(4.0);
            ui.checkbox(&mut self.keeps, KEEPS);
            return enter;
        }
        // Most databases listen only at their own computer, so `ssh` finds them there.
        let (name, hint) = match self.has_ssh {
            true => ("Database host, as the SSH host sees it", HERE),
            false => ("Host", ADDRESS),
        };
        let (host, port) = (&mut self.host, &mut self.port);
        let host = ui
            .horizontal(|ui| {
                let host = field(ui, name, TextEdit::singleline(host).hint_text(hint), left);
                self.is_unknown &= self.has_ssh || !host.changed();
                field(ui, "Port", TextEdit::singleline(port), PORT_WIDTH);
                host
            })
            .inner;
        if self.is_unknown && !self.has_ssh {
            problem(ui, UNKNOWN);
        }
        ui.add_space(4.0);
        let input = TextEdit::singleline(&mut *self.token)
            .password(true)
            .char_limit(LONGEST_TOKEN)
            .hint_text(if self.has_ssh { "optional: HonkDB can make one" } else { "hnk_…" });
        let token = field(ui, "Token", input, WIDTH);
        forget(ui, &token);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(muted(if self.has_ssh {
                "You have none, and the server is yours? Leave this empty. HonkDB makes one there, after your yes."
            } else {
                "The key to this database. The person who runs it makes a token there, and sees it one time."
            }));
            ui.hyperlink_to("Where do I get one?", TOKENS);
        });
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
        ui.add_space(4.0);
        ui.checkbox(&mut self.keeps, KEEPS);
        enter
    }

    /// The account of Google knows all that is necessary, so no field is there.
    fn is_simple(&self) -> bool {
        self.has_ssh && self.way == Way::Google && !self.by_hand
    }

    /// Before the work starts. Without a name, the connection gets the one of its machine.
    pub fn complete(&mut self) {
        if self.has_ssh && self.way == Way::Google && self.label.name.trim().is_empty() {
            self.machine.trim().clone_into(&mut self.label.name);
        }
    }

    /// Whether the person selected or wrote a machine.
    pub fn has_machine(&self) -> bool {
        !self.machine.is_empty()
    }

    /// Shows all fields, when one of them needs a correction.
    pub fn show_all(&mut self) {
        self.by_hand |= !self.machine.is_empty();
    }

    /// The first address that a person writes is the one of the computer, so it stays the one to reach.
    fn move_host(&mut self) {
        if !self.has_ssh {
            if self.host == HERE {
                self.host = std::mem::take(&mut self.ssh_host);
            }
        } else if self.ssh_host.is_empty() || self.host.is_empty() {
            let host = std::mem::replace(&mut self.host, HERE.to_owned());
            if self.ssh_host.is_empty() {
                self.ssh_host = host;
            }
        }
    }

    /// What the person wrote. The program checks the address again, before `ssh` gets it.
    pub fn place(&self) -> Result<(Place, Secrets), &'static str> {
        self.label.check()?;
        if self.has_ssh && self.way == Way::Google && self.machine.trim().is_empty() {
            return Err(match (self.by_hand, self.picker.has_list()) {
                (true, _) => "Write the name of the machine.",
                (_, true) => "Select your server above.",
                _ => "Sign in with Google above and select your server.",
            });
        }
        let place = self.fields().place(self.old.as_ref(), self.cert.clone())?;
        let token = match token_in(&self.token) {
            Some(token) => token,
            // The owner of a server gets one there, see [`super::access`].
            None if self.has_ssh => Zeroizing::default(),
            None => {
                return Err(
                    "Paste a token, or read it from a file. When you can sign in to the server with SSH, select Connect \
                     through SSH, and HonkDB can make a token there.",
                );
            }
        };
        let ssh = if self.has_ssh { self.secret.as_str() } else { "" };
        Ok((place, Secrets { token, ssh: Zeroizing::new(ssh.to_owned()) }))
    }

    /// The machine for which Google must accept a key first, because the person gave no user or no key.
    pub fn new_machine(&self) -> Option<Machine> {
        let needs_key = self.ssh_user.trim().is_empty() || self.key.is_none();
        (self.has_ssh && self.way == Way::Google && needs_key)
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
        let is_google = self.way == Way::Google;
        let ssh = self.has_ssh.then(|| SshFields {
            host: if is_google { self.machine.clone() } else { self.ssh_host.clone() },
            port: self.ssh_port.clone(),
            user: self.ssh_user.clone(),
            key: self.key.clone(),
            proxy: match self.way {
                Way::Direct => None,
                Way::Google => Some(Proxy::Google(self.google.clone())),
                Way::Command => Some(Proxy::Command(self.command.clone())),
            },
            settings: !is_google && self.kept.as_deref() == Some(self.ssh_host.trim()),
        });
        Fields { host: self.host.clone(), port: self.port.clone(), ssh }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Direct,
    Google,
    Command,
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

/// The keys that are here, so that nobody has to look for a hidden folder.
fn show_keys(ui: &mut Ui, all: &[PathBuf], key: &mut Option<PathBuf>, is_google: bool) {
    let none = if is_google { "Google's key" } else { "the usual one, or a password" };
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new("Private key").color(palette(ui).muted));
        let shown = key.as_deref().map_or_else(|| none.to_owned(), name);
        let list = ComboBox::from_id_salt("key").selected_text(shown).width(180.0);
        let list = list.show_ui(ui, |ui| {
            ui.selectable_value(key, None, none);
            for path in all {
                let entry = ui.selectable_value(key, Some(path.clone()), name(path));
                entry.on_hover_text(path.display().to_string());
            }
        });
        let list = list.response.labelled_by(label.id);
        if let Some(path) = &*key {
            list.on_hover_text(path.display().to_string());
        }
        if button(ui, icon::FILE, "Another file", Look::Quiet).clicked() {
            // The folder is hidden, so the window starts there.
            let mut files = rfd::FileDialog::new();
            if let Some(folder) = keys::folder().filter(|folder| folder.is_dir()) {
                files = files.set_directory(folder);
            }
            if let Some(path) = files.pick_file() {
                *key = Some(path);
            }
        }
    });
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
            form.has_ssh = false;
            assert!(form.place().unwrap().1.ssh.is_empty());
        }
    }
}
