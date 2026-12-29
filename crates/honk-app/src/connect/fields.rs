//! The questions of [`Form`], one after the other: first the way to the server, then only what this way needs. All that
//! most people do not need is closed.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{
    CollapsingHeader, ComboBox, Key, Response, RichText, TextEdit, Ui, text_edit::TextEditState,
};
use egui_phosphor::regular as icon;
use zeroize::Zeroizing;

use super::form::{Form, HERE, LONGEST_SECRET, LONGEST_TOKEN, WIDTH, Way};
use super::picker::Picker;
use super::tunnel::WHERE;
use crate::connections::List;
use crate::connections::errors::UNKNOWN;
use crate::connections::fields::token_in;
use crate::connections::google::{Google, Machine};
use crate::connections::keys;
use crate::connections::place::{LONGEST_PROXY, is_token};
use crate::label::Edited;
use crate::theme::palette;
use crate::ui::{Look, button, choice, icon_button, problem};

const PORT_WIDTH: f32 = 70.0;
/// Two fields in one line.
const HALF: f32 = (WIDTH - 24.0) / 2.0;
const LEFT: f32 = WIDTH - PORT_WIDTH - 24.0;
/// A file with a token can have a few more words in it.
const MOST_FILE: u64 = 64 << 10;
/// What a person can write in the field for a server.
const ADDRESS: &str = "203.0.113.10 or db.example.com";
/// What the command of a person must do.
const COMMAND: &str = "A program that connects its input and output with the SSH host, as ProxyCommand of SSH. %h is the \
                       SSH host, and %p the port.";
/// The guide has the complete commands for the clouds.
const COMMANDS: &str = "https://honkdb.com/docs/server#a-server-without-a-public-address";
/// How a person gets a token.
const TOKENS: &str = "https://honkdb.com/docs/server#where-the-token-comes-from";

/// Each way, with its icon and its words.
const WAYS: [(Way, &str, &str, &str); 4] = [
    (
        Way::Cloud,
        icon::CLOUD,
        "Log in via cloud provider",
        "Select your project and your database at Google Cloud. You need no address and no key, and no token when HonkDB is \
         there from our Linux package.",
    ),
    (
        Way::Ssh,
        icon::TERMINAL_WINDOW,
        "SSH",
        "You can sign in to the server with SSH. You need no token when HonkDB is there from our Linux package.",
    ),
    (Way::Address, icon::GLOBE, "Address and token", "Somebody gave you the host and a token."),
    (
        Way::Command,
        icon::PLUGS,
        "Another tunnel",
        "A command that reaches the server, for example for AWS or Azure.",
    ),
];

/// A field with its name above it. Returns `true` as its second part when the person pressed Enter.
fn field(ui: &mut Ui, name: &str, input: TextEdit<'_>, width: f32) -> (Response, bool) {
    ui.vertical(|ui| {
        let label = ui.label(RichText::new(name).color(palette(ui).muted));
        // Parts above the fields come and go. Without a name, the field loses the focus then.
        let input = input.id_salt(name).desired_width(width);
        let response = ui.add(input).labelled_by(label.id);
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        (response, enter)
    })
    .inner
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(palette(ui).muted));
}

impl Way {
    /// The title of the form.
    pub fn title(self) -> &'static str {
        match self {
            Self::Address => "Connect to an address",
            Self::Ssh => "Connect with SSH",
            Self::Cloud => "Log in via cloud provider",
            Self::Command => "Connect through another tunnel",
        }
    }
}

impl Form {
    /// The first question.
    pub fn choose(&mut self, ui: &mut Ui) {
        muted(ui, "How do you reach your database?");
        ui.add_space(4.0);
        for (way, icon, name, text) in WAYS {
            if choice(ui, icon, name, text, self.way == Some(way)).clicked() {
                self.select(way);
            }
        }
    }

    /// The fields for the way. Returns `true` when the person pressed Enter.
    pub fn show(&mut self, ui: &mut Ui, list: &List) -> bool {
        let Some(way) = self.way else { return false };
        if let Some(note) = &self.note {
            ui.label(note);
            ui.add_space(6.0);
        }
        let mut enter = match way {
            Way::Address => self.show_address(ui) | self.show_token(ui),
            Way::Ssh => self.show_ssh(ui, way) | self.show_login(ui),
            Way::Command => {
                let enter = self.show_command(ui);
                enter | self.show_ssh(ui, way) | self.show_login(ui)
            }
            Way::Cloud => self.show_cloud(ui, list),
        };
        // First the server, and then what the person calls it.
        if way != Way::Cloud || !self.machine.is_empty() {
            ui.add_space(8.0);
            enter |= self.label.edit(ui, WIDTH - 16.0, false, true);
        }
        ui.add_space(8.0);
        let title = RichText::new("Advanced").color(palette(ui).ink);
        let more = CollapsingHeader::new(title).id_salt("advanced").open(Some(self.is_open));
        let more = more.show_unindented(ui, |ui| {
            ui.add_space(4.0);
            self.show_more(ui, way)
        });
        if more.header_response.clicked() {
            self.is_open = !self.is_open;
        }
        enter |= more.body_returned.unwrap_or_default();
        enter
    }

    /// The first field takes the text of the keyboard, one time.
    fn focus(&mut self, field: &Response) {
        if !std::mem::replace(&mut self.has_focus, true) {
            field.request_focus();
        }
    }

    fn show_address(&mut self, ui: &mut Ui) -> bool {
        let has_ssh = self.has_ssh();
        // Most databases listen only at their own computer, so `ssh` finds them there.
        let (name, hint) = match has_ssh {
            true => ("Database host, as the SSH host sees it", HERE),
            false => ("Host", ADDRESS),
        };
        let ((host, first), (_, second)) = ui
            .horizontal(|ui| {
                let host = TextEdit::singleline(&mut self.host).hint_text(hint);
                let port = TextEdit::singleline(&mut self.port);
                (field(ui, name, host, LEFT), field(ui, "Port", port, PORT_WIDTH))
            })
            .inner;
        if !has_ssh {
            self.focus(&host);
            self.is_unknown &= !host.changed();
            if self.is_unknown {
                problem(ui, UNKNOWN);
            }
        }
        first | second
    }

    fn show_ssh(&mut self, ui: &mut Ui, way: Way) -> bool {
        let input = TextEdit::singleline(&mut self.ssh_host).hint_text(ADDRESS);
        let (host, enter) = field(ui, "SSH host", input, WIDTH - 16.0);
        self.is_unknown &= !host.changed();
        if way == Way::Ssh {
            self.focus(&host);
        }
        if self.is_unknown {
            problem(ui, UNKNOWN);
        }
        enter
    }

    fn show_command(&mut self, ui: &mut Ui) -> bool {
        let input = TextEdit::singleline(&mut self.command)
            .char_limit(LONGEST_PROXY)
            .hint_text("aws ssm start-session --target %h …");
        let (command, enter) = field(ui, "Command", input, WIDTH - 16.0);
        self.focus(&command);
        muted(ui, COMMAND);
        ui.hyperlink_to("The commands for AWS and Azure", COMMANDS);
        enter
    }

    /// The person at the other computer.
    fn show_login(&mut self, ui: &mut Ui) -> bool {
        let is_google = self.way == Some(Way::Cloud);
        let name = if self.key.is_some() { "Passphrase of the key" } else { "SSH password" };
        let ((_, first), (secret, second)) = ui
            .horizontal(|ui| {
                let hint = if is_google { "the one of Google" } else { "anna" };
                let user = TextEdit::singleline(&mut self.ssh_user).hint_text(hint);
                let secret = TextEdit::singleline(&mut *self.secret)
                    .password(true)
                    .char_limit(LONGEST_SECRET)
                    .hint_text("only if it needs one");
                (field(ui, "SSH user", user, HALF), field(ui, name, secret, HALF))
            })
            .inner;
        forget(ui, &secret);
        let keys = self.keys.get_or_insert_with(keys::all);
        show_keys(ui, keys, &mut self.key, is_google);
        first | second
    }

    fn show_cloud(&mut self, ui: &mut Ui, list: &List) -> bool {
        if !self.by_hand {
            let current = Machine { name: self.machine.clone(), google: self.google.clone() };
            if let Some(machine) = self.picker.show(ui, list, &current, &mut self.by_hand) {
                // The person can write another name for the connection at each time.
                if self.label.name.is_empty() || self.label.name == self.machine {
                    self.label.name.clone_from(&machine.name);
                }
                if machine != current {
                    // Another machine can have another user.
                    self.ssh_user.clear();
                    self.secret.clear();
                    self.key = None;
                }
                (self.machine, self.google) = (machine.name, machine.google);
            }
            return false;
        }
        let input = TextEdit::singleline(&mut self.machine).hint_text("my-machine");
        let (machine, first) = field(ui, "Name of the machine", input, WIDTH - 16.0);
        self.focus(&machine);
        let Google { project, zone } = &mut self.google;
        let ((_, second), (_, third)) = ui
            .horizontal(|ui| {
                let project = TextEdit::singleline(project).hint_text("my-project-123");
                let zone = TextEdit::singleline(zone).hint_text("us-central1-a");
                (field(ui, "Project ID", project, HALF), field(ui, "Zone", zone, HALF))
            })
            .inner;
        muted(ui, WHERE);
        if button(ui, icon::SIGN_IN, "Select it from a list", Look::Quiet).clicked() {
            self.by_hand = false;
            self.picker = Picker::default();
        }
        first | second | third
    }

    fn show_token(&mut self, ui: &mut Ui) -> bool {
        let has_ssh = self.has_ssh();
        ui.add_space(4.0);
        let input = TextEdit::singleline(&mut *self.token)
            .password(true)
            .char_limit(LONGEST_TOKEN)
            .hint_text(if has_ssh { "HonkDB makes one" } else { "hnk_…" });
        let (token, enter) = field(ui, "Token", input, WIDTH - 16.0);
        forget(ui, &token);
        if std::mem::take(&mut self.wants_token) {
            token.request_focus();
            token.scroll_to_me(None);
        }
        if self.note.is_some() && token.changed() {
            self.note = None;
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
            ui.hyperlink_to("Where do I get one?", TOKENS);
        });
        if let Some(error) = &self.file_error {
            problem(ui, error);
        }
        enter
    }

    /// What has a good value already.
    fn show_more(&mut self, ui: &mut Ui, way: Way) -> bool {
        let mut enter = false;
        if way == Way::Cloud {
            enter |= self.show_login(ui);
        }
        if way != Way::Address {
            let port = TextEdit::singleline(&mut self.ssh_port);
            enter |= field(ui, "SSH port", port, PORT_WIDTH).1;
            enter |= self.show_address(ui);
            enter |= self.show_token(ui);
        }
        ui.add_space(4.0);
        file(ui, "Certificate, optional", "Certificate", &mut self.cert);
        ui.add_space(4.0);
        ui.checkbox(&mut self.keeps, "Save the token and the password on this computer");
        enter
    }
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
    let none = if is_google { "Google's key" } else { "the usual one" };
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new("Private key").color(palette(ui).muted));
        let shown = key.as_deref().map_or_else(|| none.to_owned(), name);
        let list = ComboBox::from_id_salt("key").selected_text(shown).width(170.0).truncate();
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
    ui.horizontal_wrapped(|ui| match path {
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
