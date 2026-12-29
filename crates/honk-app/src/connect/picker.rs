//! The way to a database through the account of a person at a cloud: the cloud, then the project, then the database. A
//! step that is done keeps its line, so that the person sees what is selected and can change it.
//!
//! All clouds have these steps, see [`crate::connections::cloud`].

use std::collections::HashMap;

use eframe::egui::{
    Align, CollapsingHeader, Id, Label, Layout, RichText, Role, ScrollArea, TextEdit, Ui,
    WidgetInfo,
};
use egui_phosphor::regular as icon;

use super::search::Search;
use super::tunnel::show_install;
use crate::connections::cloud::{Account, Last, Project, Provider, Server, only};
use crate::connections::google::{Google, Help, Machine};
use crate::connections::{List, Proxy};
use crate::theme::palette;
use crate::ui::{Look, button, card_frame, choice, problem, sign, waiting};

/// With more lines, a person writes a part of the name instead.
const MANY: usize = 8;

/// The last answers, for the next form. The program of a cloud needs seconds for them.
#[derive(Clone, Default)]
struct Kept {
    account: Option<Account>,
    servers: HashMap<String, Vec<Server>>,
}

impl Kept {
    fn change(ui: &Ui, change: impl FnOnce(&mut Self)) {
        let id = Id::unique("the last answers of the cloud");
        ui.data_mut(|data| change(data.get_temp_mut_or_default(id)));
    }

    fn get(ui: &Ui) -> Self {
        ui.data(|data| data.get_temp(Id::unique("the last answers of the cloud")))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Project,
    Server,
}

/// The steps of one form.
pub struct Picker {
    provider: Provider,
    /// The ID of the project. Empty until there is one.
    project: String,
    account: Search<Account>,
    servers: Search<Vec<Server>>,
    /// The person wants another one than the selected one, so nothing is selected without a click.
    changes: Option<Part>,
    /// The part of a name that the person looks for.
    filter: String,
    has_begun: bool,
    /// The account ended during the connection. The selected server stays, and only the sign-in is missing.
    is_out: bool,
}

impl Default for Picker {
    fn default() -> Self {
        Self {
            provider: Provider::Google,
            project: String::new(),
            account: Search::default(),
            servers: Search::default(),
            changes: None,
            filter: String::new(),
            has_begun: false,
            is_out: false,
        }
    }
}

impl Picker {
    /// The next step of the person. `None` when all is selected.
    pub fn missing(&self, has_server: bool) -> Option<&'static str> {
        if has_server && self.changes.is_none() {
            return match (self.is_out, self.account.is_running()) {
                (false, _) => None,
                (true, false) => Some("Sign in to Google."),
                (true, true) => Some("Sign in on the page in your browser."),
            };
        }
        let error = self.account.error.as_ref().or(self.servers.error.as_ref());
        Some(match error.and_then(|error| Help::of(error)) {
            Some(Help::Install) => "Install Google's program, and then look again.",
            Some(Help::SignIn) => "Sign in, and select your project.",
            None if self.changes == Some(Part::Project) || self.project.is_empty() => {
                match &self.account.found {
                    Some(account) if account.projects.is_empty() => {
                        "Use an account with a project."
                    }
                    Some(_) => "Select your project above.",
                    None if self.account.is_running() => "Your projects appear above.",
                    None => "Sign in, and select your project.",
                }
            }
            None if self.servers.is_running() => "Your databases appear above.",
            None if self.servers.found.as_ref().is_some_and(Vec::is_empty) => {
                "Select a project with a machine that runs."
            }
            None => "Select your database above.",
        })
    }

    /// Asks again. With `is_new`, the person first signs in with another account.
    pub fn look(&mut self, ui: &Ui, list: &List, is_new: bool) {
        Kept::change(ui, |kept| *kept = Kept::default());
        self.filter.clear();
        let provider = self.provider;
        self.account = Search::start(ui, move |signing| provider.account(signing, is_new));
        self.servers = Search::default();
        if is_new {
            // The project of another account means nothing here.
            (self.project, self.changes) = (String::new(), Some(Part::Project));
        } else {
            self.look_in(ui, list);
        }
    }

    /// Opens the first step again after an error of the connection to the server in `project`.
    pub fn sign_out(&mut self, ui: &Ui, project: &str, error: String) {
        Kept::change(ui, |kept| *kept = Kept::default());
        self.account = Search::default();
        self.account.error = Some(error);
        project.clone_into(&mut self.project);
        (self.is_out, self.has_begun, self.changes) = (true, true, None);
    }

    fn sign_in(&mut self, ui: &Ui, list: &List) {
        if !self.is_out {
            return self.look(ui, list, true);
        }
        let provider = self.provider;
        self.account = Search::start(ui, move |signing| provider.account(signing, true));
    }

    /// Asks for the servers of the selected project, and of no other one.
    fn look_in(&mut self, ui: &Ui, list: &List) {
        self.servers = Search::default();
        if self.project.is_empty() {
            return;
        }
        self.servers.found = Kept::get(ui).servers.remove(&self.project);
        if self.servers.found.is_none() {
            let (provider, project, list) = (self.provider, self.project.clone(), list.clone());
            self.servers =
                Search::start(ui, move |signing| provider.servers(&project, &list, signing));
        }
    }

    /// The first questions of a form. The one for the project of the last time goes out together with the one for all
    /// projects, so a person who comes back waits only for the longer one.
    fn begin(&mut self, ui: &Ui, list: &List) {
        self.has_begun = true;
        if self.project.is_empty() {
            self.project = Last::of(list).read(self.provider).unwrap_or_default();
        }
        self.account.found = Kept::get(ui).account;
        match self.account.found.is_some() {
            true => self.look_in(ui, list),
            false => self.look(ui, list, false),
        }
    }

    fn select(&mut self, ui: &Ui, list: &List, project: String) {
        Last::of(list).save(self.provider, &project);
        (self.project, self.changes) = (project, None);
        self.filter.clear();
        self.look_in(ui, list);
    }

    /// Takes the answers that came since the last frame. Returns the server when there is only one that it can be.
    fn take(&mut self, ui: &Ui, list: &List) -> Option<Server> {
        if self.account.end()
            && let Some(account) = &self.account.found
        {
            Kept::change(ui, |kept| kept.account = Some(account.clone()));
            self.is_out = false;
            let is_gone =
                !account.is_cut && !account.projects.iter().any(|one| one.id == self.project);
            if is_gone && !self.project.is_empty() {
                // The project of the last time belongs to another account.
                (self.project, self.servers) = (String::new(), Search::default());
            }
            if let ([only], true, None) =
                (&*account.projects, self.project.is_empty(), self.changes)
            {
                self.select(ui, list, only.id.clone());
            } else if self.servers.error.is_some() {
                // The question before the sign-in had no account.
                self.look_in(ui, list);
            }
        }
        let is_there = self.servers.end();
        let found = self.servers.found.as_ref()?;
        if is_there {
            Kept::change(ui, |kept| {
                kept.servers.insert(self.project.clone(), found.clone());
            });
        }
        if self.changes.is_some() { None } else { only(found).cloned() }
    }

    /// Returns another machine than `current` after a change. Its name is empty when the person selected only another
    /// project.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        list: &List,
        current: &Machine,
        by_hand: &mut bool,
    ) -> Option<Machine> {
        let mut selected = None;
        let has_server = !current.name.is_empty();
        if has_server && self.changes.is_none() && !self.has_begun {
            self.project.clone_from(&current.google.project);
        } else if !self.has_begun {
            self.begin(ui, list);
        }
        let before = self.project.clone();
        if let Some(server) = self.take(ui, list).filter(|_| !has_server) {
            selected = Some(machine(server));
        } else if has_server && before != self.project {
            // The person signed in with an account that does not see the project of the server.
            let google = Google { project: self.project.clone(), zone: String::new() };
            selected = Some(Machine { name: String::new(), google });
        }
        let p = palette(ui);
        card_frame(p).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            self.show_provider(ui, list);
            ui.separator();
            let project = self.project.clone();
            if self.show_project(ui, list) || project != self.project {
                // The old server stays until there is a new project.
                let google = Google { project: self.project.clone(), zone: String::new() };
                selected = Some(Machine { name: String::new(), google });
            }
            if !self.project.is_empty() && self.changes != Some(Part::Project) {
                ui.separator();
                let shown = selected.as_ref().unwrap_or(current).clone();
                selected = self.show_server(ui, list, &shown).or(selected.take());
            }
        });
        if (selected.as_ref().unwrap_or(current).name.is_empty() || self.changes.is_some())
            && !self.account.is_running()
        {
            ui.horizontal_wrapped(|ui| {
                if button(ui, icon::ARROW_CLOCKWISE, "Look again", Look::Quiet).clicked() {
                    self.look(ui, list, false);
                }
                let text = "Enter the names by hand";
                if button(ui, icon::PENCIL_SIMPLE, text, Look::Ghost).clicked() {
                    *by_hand = true;
                }
            });
        }
        selected
    }

    /// There is only one cloud, so nothing is left to select.
    fn show_provider(&mut self, ui: &mut Ui, list: &List) {
        let account = self.account.found.as_ref();
        let detail = account.map_or_else(String::new, |one| one.name.clone());
        let change = account.map(|_| "Use another account");
        let error = self.account.error.clone().or_else(|| self.servers.error.clone());
        let is_missing = error.as_deref().is_some_and(|error| Help::of(error).is_some());
        // A server of a saved connection is there before anybody asks for the account.
        let is_done = account.is_some() || self.account.is_new();
        if !is_done || is_missing {
            open_line(ui, "Provider", self.provider.name());
        } else if line(ui, "Provider", self.provider.name(), &detail, change) {
            self.look(ui, list, true);
        }
        if self.account.is_running() {
            let text = "Looking for your projects. If a page opens in your browser, sign in there.";
            waiting(ui, text);
        }
        if let Some(error) = error.filter(|_| !self.account.is_running()) {
            problem(ui, &error);
            show_install(ui, &error);
            if (self.is_out || Help::of(&error) == Some(Help::SignIn))
                && button(ui, icon::SIGN_IN, "Sign in to Google", Look::Main).clicked()
            {
                self.sign_in(ui, list);
            }
        }
    }

    /// Returns `true` when the person selected a project.
    fn show_project(&mut self, ui: &mut Ui, list: &List) -> bool {
        let projects = self.account.found.as_ref().map(|account| account.projects.as_slice());
        if !self.project.is_empty() && self.changes != Some(Part::Project) {
            let name = projects.and_then(|all| all.iter().find(|one| one.id == self.project));
            let name = name.map(|one| one.name.as_str()).filter(|name| !name.is_empty());
            let id =
                if name.is_some_and(|name| name != self.project) { &*self.project } else { "" };
            if line(ui, "Project", name.unwrap_or(&self.project), id, Some("Change the project")) {
                self.changes = Some(Part::Project);
                self.filter.clear();
                if self.account.is_new() {
                    self.has_begun = true;
                    self.account.found = Kept::get(ui).account;
                    if self.account.found.is_none() {
                        let provider = self.provider;
                        self.account =
                            Search::start(ui, move |signing| provider.account(signing, false));
                    }
                }
            }
            return false;
        }
        let Some(projects) = projects else {
            open_line(ui, "Project", "");
            return false;
        };
        if projects.is_empty() {
            open_line(ui, "Project", "");
            ui.label("This account sees no project. Use another account, or ask the owner of the project for access.");
            return false;
        }
        open_line(ui, "Project", "Select your project:");
        search(ui, &mut self.filter, projects.len(), "Find a project");
        let filter = self.filter.trim().to_lowercase();
        let has = |one: &&Project| [&one.name, &one.id].iter().any(|text| is_in(&filter, text));
        let mut selected = None;
        scroll(ui, "projects", |ui| {
            for Project { id, name } in projects.iter().filter(has) {
                let name = if name.is_empty() { id } else { name };
                if choice(ui, icon::FOLDER, name, id, *id == self.project).clicked() {
                    selected = Some(id.clone());
                }
            }
        });
        if !projects.iter().any(|one| has(&one)) {
            ui.label("No project has this name.");
        }
        if self.account.found.as_ref().is_some_and(|account| account.is_cut) {
            ui.label("Only the first projects are here. Enter the names by hand for another one.");
        }
        let Some(project) = selected else { return false };
        if project == self.project {
            // The same one again.
            self.changes = None;
            return false;
        }
        self.select(ui, list, project);
        true
    }

    /// Returns the server that the person selects.
    fn show_server(&mut self, ui: &mut Ui, list: &List, current: &Machine) -> Option<Machine> {
        if !current.name.is_empty() && self.changes != Some(Part::Server) {
            let zone = &current.google.zone;
            if line(ui, "Database", &current.name, zone, Some("Change the database")) {
                self.changes = Some(Part::Server);
                self.filter.clear();
                self.has_begun = true;
                if self.servers.is_new() {
                    self.look_in(ui, list);
                }
            }
            return None;
        }
        if self.servers.is_running() {
            open_line(ui, "Database", "");
            waiting(ui, "Looking for the databases of this project.");
            return None;
        }
        let Some(all) = &self.servers.found else {
            open_line(ui, "Database", "");
            return None;
        };
        if all.is_empty() {
            open_line(ui, "Database", "");
            ui.label("No machine runs in this project. Select another project, or start your server in Google Cloud.");
            return None;
        }
        let count = all.iter().filter(|one| one.has_honk).count();
        let text = match count {
            // The cloud lists computers, and nothing says what runs there.
            0 => "Google does not say which machine has HonkDB. Select yours:",
            _ => "Select your database:",
        };
        open_line(ui, "Database", text);
        search(ui, &mut self.filter, all.len(), "Find a machine");
        let filter = self.filter.trim().to_lowercase();
        let has = |one: &&Server| [&*one.name, one.zone()].iter().any(|text| is_in(&filter, text));
        let mut selected = None;
        let mut show = |ui: &mut Ui, all: &[Server], sign: &str| {
            for server in all.iter().filter(has) {
                let is_selected =
                    server.name == current.name && server.zone() == current.google.zone;
                if choice(ui, sign, &server.name, server.zone(), is_selected).clicked() {
                    selected = Some(machine(server.clone()));
                }
            }
        };
        let (honk, others) = all.split_at(count);
        scroll(ui, "servers", |ui| {
            if honk.is_empty() {
                return show(ui, others, icon::DESKTOP_TOWER);
            }
            show(ui, honk, icon::DATABASE);
            if others.iter().any(|one| has(&one)) {
                let title = RichText::new(format!(
                    "Other machines ({})",
                    others.iter().filter(has).count()
                ));
                // A name that the person looks for can be there.
                let is_open = (!filter.is_empty()).then_some(true);
                let more = CollapsingHeader::new(title).id_salt("others").open(is_open);
                more.show_unindented(ui, |ui| show(ui, others, icon::DESKTOP_TOWER));
            }
        });
        if !all.iter().any(|one| has(&one)) {
            ui.label("No machine has this name.");
        }
        if selected.is_some() {
            self.changes = None;
        }
        selected
    }
}

fn machine(Server { name, proxy, .. }: Server) -> Machine {
    let google = match proxy {
        Proxy::Google(google) => google,
        Proxy::Command(_) => Google::default(),
    };
    Machine { name, google }
}

fn is_in(filter: &str, text: &str) -> bool {
    filter.is_empty() || text.to_lowercase().contains(filter)
}

/// A field for a part of the name, when the list is long.
fn search(ui: &mut Ui, filter: &mut String, count: usize, name: &str) {
    if count > MANY {
        let input = TextEdit::singleline(filter).hint_text(name).id_salt(name);
        let field = ui.add(input.desired_width(ui.available_width() - 16.0));
        field.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::TextInput, true, name);
            info.current_text_value = Some(filter.clone());
            info
        });
    }
}

fn scroll(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().id_salt(name).max_height(190.0).show(ui, content);
}

/// A step that is done. Returns `true` when the person wants another one.
fn line(ui: &mut Ui, name: &str, value: &str, detail: &str, change: Option<&str>) -> bool {
    let p = palette(ui);
    let mut is_changed = false;
    ui.horizontal_top(|ui| {
        sign(ui, icon::CHECK_CIRCLE, 18.0, p.live);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if let Some(change) = change {
                is_changed = button(ui, "", change, Look::Ghost).clicked();
            }
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(name).size(12.0).color(p.muted));
                ui.add(Label::new(RichText::new(value).size(14.5).strong()).wrap());
                if !detail.is_empty() {
                    ui.add(Label::new(RichText::new(detail).size(12.5).color(p.muted)).wrap());
                }
            });
        });
    });
    is_changed
}

/// The step of now.
fn open_line(ui: &mut Ui, name: &str, text: &str) {
    let p = palette(ui);
    ui.horizontal_top(|ui| {
        sign(ui, icon::CIRCLE, 18.0, p.muted);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(name).size(12.0).color(p.muted));
            if !text.is_empty() {
                ui.add(Label::new(RichText::new(text)).wrap());
            }
        });
    });
}
