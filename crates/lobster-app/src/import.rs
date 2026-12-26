//! The import: open a file, check what each tab becomes, and import all tabs at once.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use eframe::egui::{Context, ProgressBar, ScrollArea, Ui, UiBuilder};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Database, RoleChange, Snapshot};
use lobster_import::{
    Imported, KINDS, NewField, Recipe, Source, Suggestion, Tab, read_tabs, suggest,
};

use crate::app::Action;
use crate::grid::with_separators;
use crate::import_fields::{ASKS_AGAIN, Consent, RoleConsent};
use crate::import_tab::{LinkTarget, TabView};
use crate::mascot;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, heading, is_narrow, problem, tabs};

/// The extension of a saved recipe.
const RECIPE: &str = "recipe";
/// A recipe is a short text. A larger file is something else.
const MAX_RECIPE: u64 = 1 << 20;
/// Each preview needs a thread, and a workbook can have hundreds of tabs.
const MAX_THREADS: usize = 4;
/// The room for the button under the content.
const FOOTER: f32 = 58.0;

#[derive(Default)]
pub struct Import {
    path: PathBuf,
    reading: Option<Task<Result<Loaded, String>>>,
    file: Option<Loaded>,
    error: Option<String>,
}

/// A file that was read, and what to do with it.
struct Loaded {
    tabs: Arc<Vec<Tab>>,
    views: Vec<TabView>,
    selected: usize,
    run: Option<Run>,
    role_consent: RoleConsent,
    /// The roles that work again with all rows. They are known only after an import that asks again,
    /// and until the next change of a tab.
    known_roles: Option<Vec<RoleChange>>,
}

/// An import that runs on another thread.
struct Run {
    task: Option<Task<Result<Ended, String>>>,
    total: usize,
    /// The records that are done. It is only for the progress bar, so `Relaxed` is enough.
    done: Arc<AtomicUsize>,
    /// Asks the import to stop. No other data depends on it, so `Relaxed` is enough.
    stop: Arc<AtomicBool>,
}

/// How an import ends without an error.
enum Ended {
    Done(Vec<Imported>),
    /// Nothing was written, because the person did not say yes to these fields of each tab, or to
    /// these roles.
    Asks(Vec<Vec<NewField>>, Vec<RoleChange>),
}

impl Import {
    /// Reads a file and suggests what to do with it. A recipe changes the file that is open.
    pub fn open(&mut self, ctx: &Context, db: &Database, path: PathBuf) {
        self.error = None;
        if path.extension().is_some_and(|extension| extension == RECIPE) {
            self.error = self.use_recipe(&path).err();
            return;
        }
        self.file = None;
        self.path.clone_from(&path);
        let db = db.clone();
        self.reading = Some(Task::start(ctx, move || {
            let tabs = read_tabs(&path).map_err(|e| e.to_string())?;
            let snapshot = db.read().map_err(|e| e.to_string())?;
            let suggestion = suggest(&tabs, snapshot.catalog()).map_err(|e| e.to_string())?;
            Ok(Loaded::new(tabs, suggestion))
        }));
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        let is_ready = |file: &Loaded| {
            file.run.is_none() && file.views.iter().all(|view| !view.is_on || !view.is_old())
        };
        self.reading.is_none() && self.file.as_ref().is_none_or(is_ready)
    }

    fn file_name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    fn use_recipe(&mut self, path: &Path) -> Result<(), String> {
        let Some(file) = &mut self.file else {
            return Err("Open the file with the data first, and then the recipe".into());
        };
        let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > MAX_RECIPE {
            return Err("This file is too large for a recipe".into());
        }
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let recipe = Recipe::read(&text).map_err(|e| e.to_string())?;
        file.use_recipe(&recipe).map_err(|e| e.to_string())
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Vec<Action> {
        heading(ui, "Import a file");
        ui.add_space(4.0);
        // Another file during an import would hide the result of the import.
        let is_running = self.file.as_ref().is_some_and(|f| f.run.is_some());
        ui.add_enabled_ui(!is_running, |ui| self.show_file(ui, db));
        match finished(&mut self.reading) {
            Some(Ok(file)) => self.file = Some(file),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if let Some(error) = &self.error {
            ui.add_space(8.0);
            problem(ui, error);
        }
        let mut actions = Vec::new();
        if let Some(file) = &mut self.file {
            ui.add_space(8.0);
            match file.show(ui, db, snapshot.catalog()) {
                Some(Ok(imported)) => {
                    actions.push(Action::Changed(summary(&imported)));
                    if let Some(first) = imported.into_iter().next() {
                        let filter = String::new();
                        actions.push(Action::Browse { collection: first.into, filter });
                    }
                    *self = Self::default();
                }
                Some(Err(error)) => self.error = Some(error),
                None => {}
            }
        } else if self.reading.is_none() {
            ui.vertical_centered(|ui| {
                let side = (ui.available_height() * 0.5).clamp(160.0, 320.0);
                ui.add_space((ui.available_height() - side - 80.0).max(0.0) * 0.4);
                mascot::show(ui, side);
                ui.label(title("Drop a file here", 22.0));
                ui.label("Excel, CSV or JSON. You see each tab before anything is saved.");
            });
        }
        actions
    }

    fn show_file(&mut self, ui: &mut Ui, db: &Database) {
        // With a file, the main action is the import.
        let look = if self.file.is_some() { Look::Quiet } else { Look::Main };
        ui.horizontal(|ui| {
            if button(ui, icon::FOLDER_OPEN, "Choose a file", look).clicked() {
                let dialog = rfd::FileDialog::new().add_filter("Excel, CSV or JSON", &KINDS);
                if let Some(path) = dialog.pick_file() {
                    self.open(ui.ctx(), db, path);
                }
            }
            if self.reading.is_some() {
                ui.spinner();
            }
            let Some(file) = &self.file else { return };
            if !is_narrow(ui) {
                ui.label(self.file_name());
            }
            let hint = "A recipe keeps the tabs, the steps and the links for the next file";
            if button(ui, icon::SCROLL, "Use a recipe", Look::Ghost).on_hover_text(hint).clicked()
                && let Some(path) =
                    rfd::FileDialog::new().add_filter("Recipe", &[RECIPE]).pick_file()
            {
                self.error = self.use_recipe(&path).err();
            } else if button(ui, icon::FLOPPY_DISK, "Save the recipe", Look::Ghost)
                .on_hover_text(hint)
                .clicked()
            {
                let name = self.path.with_extension(RECIPE);
                let name = name.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let dialog = rfd::FileDialog::new().add_filter("Recipe", &[RECIPE]);
                if let Some(path) = dialog.set_file_name(name).save_file() {
                    let text = file.recipe().to_string();
                    self.error = fs::write(path, text).err().map(|e| e.to_string());
                }
            }
        });
    }
}

/// What the notice says after an import.
fn summary(imported: &[Imported]) -> String {
    let records: usize = imported.iter().map(|tab| tab.records).sum();
    let records = with_separators(&records.to_string());
    let text = match imported {
        [_] => format!("Imported {records} records"),
        _ => format!("Imported {records} records from {} tabs", imported.len()),
    };
    match imported.iter().map(|tab| tab.replaced_files).sum::<usize>() {
        0 => text,
        1 => format!("{text}, and replaced 1 file"),
        files => format!("{text}, and replaced {} files", with_separators(&files.to_string())),
    }
}

impl Loaded {
    fn new(tabs: Vec<Tab>, suggestion: Suggestion) -> Self {
        let Suggestion { recipe, notes, .. } = suggestion;
        let is_single = tabs.len() == 1;
        let view = |tab: &Tab| {
            let mut recipes = recipe.tabs.iter();
            let recipe = recipes.find(|recipe| is_single || recipe.tab == tab.name).cloned();
            let notes = notes.iter().filter(|note| is_single || note.tab == tab.name);
            TabView::new(tab, recipe, notes.map(|note| note.text.clone()).collect())
        };
        let views = tabs.iter().map(view).collect();
        Self {
            tabs: Arc::new(tabs),
            views,
            selected: 0,
            run: None,
            role_consent: RoleConsent::default(),
            known_roles: None,
        }
    }

    fn use_recipe(&mut self, recipe: &Recipe) -> lobster_import::Result<()> {
        // A recipe for another file must not change a part of this one.
        for tab in &recipe.tabs {
            tab.find(&self.tabs)?;
        }
        let is_single = self.tabs.len() == 1;
        let view = |tab: &Tab| {
            let mut recipes = recipe.tabs.iter();
            let recipe = recipes.find(|recipe| is_single || recipe.tab == tab.name);
            TabView::new(tab, recipe.cloned(), Vec::new())
        };
        self.views = self.tabs.iter().map(view).collect();
        Ok(())
    }

    fn recipe(&self) -> Recipe {
        let tabs = self.views.iter().filter(|view| view.is_on);
        Recipe { tabs: tabs.map(|view| view.recipe.clone()).collect() }
    }

    /// Returns the result when an import ends.
    fn show(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        catalog: &Catalog,
    ) -> Option<Result<Vec<Imported>, String>> {
        if let Some(run) = &mut self.run {
            let result = finished(&mut run.task);
            show_progress(ui, run);
            if result.is_some() {
                self.run = None;
            }
            return result.map(|ended| match ended? {
                Ended::Done(imported) => Ok(imported),
                Ended::Asks(fields, roles) => {
                    self.known_roles = Some(roles);
                    let views = self.views.iter_mut().filter(|view| view.is_on);
                    views.zip(fields).for_each(|(view, fields)| view.ask(fields));
                    Err(ASKS_AGAIN.to_owned())
                }
            });
        }
        if self.views.iter().any(|view| view.is_on && view.is_old()) {
            self.known_roles = None;
        }
        let mut threads = self.views.iter().filter(|view| view.is_loading()).count();
        for view in self.views.iter_mut().filter(|view| view.is_on) {
            if view.is_loading() || threads < MAX_THREADS {
                view.load(ui.ctx(), &self.tabs, catalog);
                threads += usize::from(view.is_loading());
            }
        }
        if self.views.len() > 1 {
            self.show_tabs(ui);
        }
        let roles = self.roles_changed(catalog);
        self.role_consent.show(ui, &roles);
        let targets = self.targets(catalog);
        let mut area = ui.available_rect_before_wrap();
        area.max.y = (area.max.y - FOOTER).max(area.min.y + 160.0);
        let view = &mut self.views[self.selected];
        let content = UiBuilder::new().max_rect(area).id_salt(("tab", self.selected));
        ui.scope_builder(content, |ui| {
            if view.is_on {
                view.show(ui, catalog, &targets);
            } else {
                ui.label("This tab is not a part of the import.");
            }
        });
        ui.advance_cursor_after_rect(area);
        ui.add_space(10.0);
        self.show_start(ui, db, catalog);
        None
    }

    /// One mark for each tab, and the switch for the selected one.
    fn show_tabs(&mut self, ui: &mut Ui) {
        ScrollArea::horizontal().id_salt("tabs").show(ui, |ui| {
            let mark = |view: &TabView| if view.is_on { icon::CHECK_CIRCLE } else { icon::CIRCLE };
            let views = self.views.iter().enumerate();
            let options: Vec<_> =
                views.map(|(i, view)| (i, mark(view), view.name.as_str())).collect();
            tabs(ui, "file tabs", &options, &mut self.selected);
        });
        if ui.checkbox(&mut self.views[self.selected].is_on, "Import this tab").changed() {
            self.known_roles = None;
        }
    }

    /// The roles that work again with the new names of all tabs. The previews know only the first rows,
    /// so the import looks again.
    fn roles_changed(&self, catalog: &Catalog) -> Vec<RoleChange> {
        if let Some(roles) = &self.known_roles {
            return roles.clone();
        }
        // This runs for each frame, and nearly always there is no such role.
        if catalog.broken_roles().is_empty() {
            return Vec::new();
        }
        let on = self.views.iter().filter(|view| view.is_on);
        let after = on.fold(catalog.clone(), |after, view| view.after(&after));
        let mut changed = catalog.roles_changed(&after);
        changed.retain(|role| role.works);
        changed
    }

    /// The collections that a column can link to, with those that this import creates.
    fn targets(&self, catalog: &Catalog) -> Vec<LinkTarget> {
        let fields =
            |c: &lobster_core::Collection| c.fields.iter().map(|f| f.name.clone()).collect();
        let known = catalog.collections.iter().map(|c| (c.name.clone(), fields(c)));
        let mut targets: Vec<LinkTarget> = known.collect();
        for view in self.views.iter().filter(|view| view.is_on) {
            let target = view.as_target();
            if targets.iter().all(|(name, _)| *name != target.0) {
                targets.push(target);
            }
        }
        targets
    }

    fn show_start(&mut self, ui: &mut Ui, db: &Database, catalog: &Catalog) {
        let on: Vec<&TabView> = self.views.iter().filter(|view| view.is_on).collect();
        let records: usize = on.iter().map(|view| view.records().0).sum();
        let is_exact = on.iter().all(|view| view.records().1);
        let count = with_separators(&records.to_string());
        let about = if is_exact { "" } else { "about " };
        let text = match on.len() {
            1 => format!("Import {about}{count} records"),
            tabs => format!("Import {about}{count} records from {tabs} tabs"),
        };
        let has_roles = self.role_consent.is_given(&self.roles_changed(catalog));
        let is_ready = !on.is_empty() && has_roles && on.iter().all(|view| view.is_ready(catalog));
        let problem = on.iter().find(|view| !view.is_ready(catalog) && !view.is_old());
        let problem = problem.map(|view| format!("Look at the tab '{}' first", view.name));
        let problem = match has_roles {
            true => problem,
            false => Some("Answer the question about the roles first".to_owned()),
        };
        ui.horizontal(|ui| {
            let start = ui.add_enabled_ui(is_ready, |ui| {
                button(ui, icon::DOWNLOAD_SIMPLE, &text, Look::Main).clicked()
            });
            if start.inner {
                let zone = catalog.zone().map_err(|e| e.to_string());
                self.run = Some(self.start(ui.ctx(), db, zone, records));
            }
            match problem {
                Some(text) if self.views.len() > 1 || !has_roles => {
                    ui.label(note(text, palette(ui)))
                }
                _ => ui.label(note("All or nothing: an error changes no record", palette(ui))),
            };
        });
    }

    fn start(
        &self,
        ctx: &Context,
        db: &Database,
        zone: Result<lobster_core::Zone, String>,
        total: usize,
    ) -> Run {
        let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let task = {
            let (db, tabs, recipe) = (db.clone(), Arc::clone(&self.tabs), self.recipe());
            let (done, stop) = (Arc::clone(&done), Arc::clone(&stop));
            let on = self.views.iter().filter(|view| view.is_on);
            let consents: Vec<Consent> = on.map(TabView::consent).collect();
            let role_consent = self.role_consent.clone();
            Task::start(ctx, move || {
                let progress = |count| {
                    done.store(count, Ordering::Relaxed);
                    !stop.load(Ordering::Relaxed)
                };
                let tables = recipe.tables_until(&tabs, zone?, &stop).map_err(|e| e.to_string())?;
                let mut asks = None;
                // The question came from the first rows, and another program can change the roles.
                let agrees = |catalog: &Catalog, tables: &[Source]| {
                    let tabs = recipe.tabs.iter().zip(tables);
                    let fields: Vec<_> =
                        tabs.map(|(tab, table)| tab.fields_to_add(table, catalog)).collect();
                    let mut tabs = recipe.tabs.iter().zip(&consents).zip(&fields);
                    let roles = recipe.roles_changed(catalog, tables);
                    let is_agreed = role_consent.is_given(&roles)
                        && tabs.all(|((tab, consent), fields)| {
                            consent.is_given(catalog, &tab.into, fields)
                        });
                    asks = (!is_agreed).then_some((fields, roles));
                    is_agreed
                };
                let result = recipe.run_if(&db, tables, agrees, progress);
                match asks {
                    Some((fields, roles)) => Ok(Ended::Asks(fields, roles)),
                    None => result.map(Ended::Done).map_err(|e| e.to_string()),
                }
            })
        };
        Run { task: Some(task.on_fault(CHANGE_FAULT)), total, done, stop }
    }
}

fn show_progress(ui: &mut Ui, run: &Run) {
    let done = run.done.load(Ordering::Relaxed);
    let [count, all] = [done, run.total].map(|n| with_separators(&n.to_string()));
    let part = done as f32 / run.total.max(1) as f32;
    let bar = ProgressBar::new(part).fill(palette(ui).press);
    let text =
        if done == 0 { "Cleaning the data".into() } else { format!("{count} of {all} records") };
    ui.add(bar.text(text));
    if button(ui, icon::X, "Stop", Look::Quiet).on_hover_text("Nothing is saved").clicked() {
        run.stop.store(true, Ordering::Relaxed);
    }
    ui.ctx().request_repaint_after(Duration::from_millis(60));
}
