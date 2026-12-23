//! The import wizard: pick a file, check the columns, and import.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use eframe::egui::{ComboBox, Context, Grid, ProgressBar, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Collection, Database, Field, ID, Snapshot, Type, clean_name};
use lobster_import::{Plan, Source, Target, suggest_link};

use crate::app::Action;
use crate::grid::with_separators;
use crate::mascot;
use crate::schema::{type_name, type_picker};
use crate::task::{Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, card, heading};

const SAMPLES: usize = 3;
const SAMPLE_LEN: usize = 44;
/// A column with more different texts is probably not a choice.
const MAX_CHOICES: usize = 50;

/// For each column of a file: the choice type with its texts, if it has text and can be one.
type ChoiceTypes = Vec<Option<Type>>;

#[derive(Default)]
pub struct Import {
    file_name: String,
    reading: Option<Task<Result<(Source, ChoiceTypes), String>>>,
    file: Option<Loaded>,
    error: Option<String>,
}

/// A file that was read, and what to do with it.
struct Loaded {
    source: Arc<Source>,
    choices: ChoiceTypes,
    /// `None` until the first frame, which makes the plan from the catalog.
    plan: Option<Plan>,
    into: String,
    run: Option<Run>,
}

/// An import that runs on another thread.
struct Run {
    task: Option<Task<Result<usize, String>>>,
    /// The records that are done. It is only for the progress bar, so `Relaxed` is enough.
    done: Arc<AtomicUsize>,
    /// Asks the import to stop. No other data depends on it, so `Relaxed` is enough.
    stop: Arc<AtomicBool>,
}

impl Import {
    /// Reads a file.
    pub fn open(&mut self, ctx: &Context, path: PathBuf) {
        self.file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.file = None;
        self.error = None;
        self.reading = Some(Task::start(ctx, move || {
            let source = Source::read(&path).map_err(|e| e.to_string())?;
            let choice = |column| {
                let is_text = source.detect_type(column) == Type::String;
                let choices = is_text.then(|| source.choices(column, MAX_CHOICES))?;
                choices.map(Type::Choice)
            };
            let choices = (0..source.names.len()).map(choice).collect();
            Ok((source, choices))
        }));
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.reading.is_none() && self.file.as_ref().is_none_or(|f| f.run.is_none())
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Vec<Action> {
        heading(ui, "Import a file");
        ui.add_space(4.0);
        // Another file during an import would hide the result of the import.
        let is_running = self.file.as_ref().is_some_and(|f| f.run.is_some());
        ui.add_enabled_ui(!is_running, |ui| self.show_file(ui));
        match finished(&mut self.reading) {
            Some(Ok((source, choices))) => {
                let stem = Path::new(&self.file_name).file_stem().unwrap_or_default();
                let into = clean_name(&stem.to_string_lossy());
                let source = Arc::new(source);
                self.file = Some(Loaded { source, choices, plan: None, into, run: None });
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let mut actions = Vec::new();
        if let Some(file) = &mut self.file {
            ui.add_space(10.0);
            match file.show(ui, db, snapshot.catalog()) {
                Some(Ok(count)) => {
                    let count = with_separators(&count.to_string());
                    let collection = std::mem::take(&mut file.into);
                    actions.push(Action::Changed(format!("Imported {count} records")));
                    actions.push(Action::Browse { collection, filter: String::new() });
                    *self = Self::default();
                }
                Some(Err(error)) => self.error = Some(error),
                None => {}
            }
        }
        if let Some(error) = &self.error {
            ui.add_space(8.0);
            ui.colored_label(palette(ui).cooked, error);
        }
        if self.file.is_none() && self.reading.is_none() {
            ui.vertical_centered(|ui| {
                let side = (ui.available_height() * 0.5).clamp(160.0, 320.0);
                ui.add_space((ui.available_height() - side - 80.0).max(0.0) * 0.4);
                mascot::show(ui, side);
                ui.label(title("Drop a file here", 22.0));
                ui.label("CSV, JSON or JSON lines. You see the fields before anything is saved.");
            });
        }
        actions
    }

    fn show_file(&mut self, ui: &mut Ui) {
        // With a file, the main action is the import.
        let look = if self.file.is_some() { Look::Quiet } else { Look::Main };
        ui.horizontal(|ui| {
            if button(ui, icon::FOLDER_OPEN, "Choose a file", look).clicked() {
                let kinds = ["csv", "json", "jsonl", "ndjson"];
                let dialog = rfd::FileDialog::new().add_filter("CSV or JSON", &kinds);
                if let Some(path) = dialog.pick_file() {
                    self.open(ui.ctx(), path);
                }
            }
            if self.reading.is_some() {
                ui.spinner();
            }
            if let Some(file) = &self.file {
                let rows = with_separators(&file.source.rows.len().to_string());
                ui.label(format!("{}: {rows} records", self.file_name));
            }
        });
    }
}

impl Loaded {
    /// Returns the result when an import ends.
    fn show(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        catalog: &Catalog,
    ) -> Option<Result<usize, String>> {
        if let Some(run) = &mut self.run {
            let result = finished(&mut run.task);
            show_progress(ui, run, self.source.rows.len());
            if result.is_some() {
                self.run = None;
            }
            return result;
        }
        let p = palette(ui);
        let mut into = self.into.clone();
        ui.horizontal(|ui| {
            ui.label("Import into");
            ui.add(TextEdit::singleline(&mut into).desired_width(200.0));
            let existing = ComboBox::from_id_salt("existing").selected_text("Existing collections");
            existing.show_ui(ui, |ui| {
                for collection in &catalog.collections {
                    ui.selectable_value(&mut into, collection.name.clone(), &collection.name);
                }
            });
            let exists = catalog.collection(&into).is_ok();
            let what = if exists { "Adds to this collection" } else { "Creates this collection" };
            ui.label(note(what, p));
        });
        if into != self.into || self.plan.is_none() {
            self.plan = Some(first_plan(&self.source, &into, catalog));
            self.into = into;
        }
        let plan = self.plan.as_mut()?;
        ui.add_space(8.0);
        let height = (ui.available_height() - 110.0).max(120.0);
        card(ui, |ui| {
            ScrollArea::both().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                show_columns(ui, &self.source, &self.choices, plan, catalog);
            });
        });
        ui.add_space(10.0);
        let rows = with_separators(&self.source.rows.len().to_string());
        let text = format!("Import {rows} records");
        if button(ui, icon::DOWNLOAD_SIMPLE, &text, Look::Main).clicked() {
            self.run = Some(start(ui.ctx(), db, &self.source, plan));
        }
        None
    }
}

/// Makes a plan, and makes a link of each column that looks like one.
fn first_plan(source: &Source, into: &str, catalog: &Catalog) -> Plan {
    let mut plan = Plan::new(source, into, catalog);
    if catalog.collection(into).is_err() {
        for target in &mut plan.targets {
            if let Target::Field(field) = target
                && let Some(link) = suggest_link(catalog, field)
            {
                *field = Field::new(field.name.clone(), Type::Link(link.to_owned()));
            }
        }
    }
    plan
}

fn show_columns(
    ui: &mut Ui,
    source: &Source,
    choices: &[Option<Type>],
    plan: &mut Plan,
    catalog: &Catalog,
) {
    let muted = palette(ui).muted;
    let existing = catalog.collection(&plan.into).ok();
    Grid::new("columns").num_columns(5).spacing([22.0, 10.0]).show(ui, |ui| {
        for name in ["Column", "First values", "Use as", "Field", "Type"] {
            ui.colored_label(muted, name);
        }
        ui.end_row();
        for (column, target) in plan.targets.iter_mut().enumerate() {
            ui.label(&source.names[column]);
            ui.colored_label(muted, sample(source, column));
            show_use(ui, source, column, target, existing);
            if let Target::Field(field) = target {
                show_field(ui, column, field, choices[column].as_ref(), catalog, existing);
            }
            ui.end_row();
        }
    });
}

/// The first values of a column.
fn sample(source: &Source, column: usize) -> String {
    let values = source.rows.iter().map(|row| &row[column]).filter(|v| !v.is_null());
    let texts = values.map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned));
    let texts: Vec<String> = texts.take(SAMPLES).collect();
    texts.join(", ").chars().take(SAMPLE_LEN).collect()
}

/// Selects a field, the record id, or nothing for a column.
fn show_use(
    ui: &mut Ui,
    source: &Source,
    column: usize,
    target: &mut Target,
    existing: Option<&Collection>,
) {
    let name = match target {
        Target::Skip => "Do not import",
        Target::Id => "Record id",
        Target::Field(_) => "Field",
    };
    ComboBox::from_id_salt(("use", column)).selected_text(name).show_ui(ui, |ui| {
        let field = if let Target::Field(field) = target {
            field.clone()
        } else {
            let name = &source.names[column];
            let known = existing.and_then(|c| c.fields.iter().find(|f| f.name == *name));
            let name = if name == ID { "ext_id" } else { name };
            known.cloned().unwrap_or_else(|| Field::new(name, source.detect_type(column)))
        };
        ui.selectable_value(target, Target::Field(field), "Field");
        if source.has_valid_ids(column) {
            ui.selectable_value(target, Target::Id, "Record id");
        }
        ui.selectable_value(target, Target::Skip, "Do not import");
    });
}

/// Selects a field of an existing collection, or edits a new field.
fn show_field(
    ui: &mut Ui,
    column: usize,
    field: &mut Field,
    choice: Option<&Type>,
    catalog: &Catalog,
    existing: Option<&Collection>,
) {
    if let Some(collection) = existing {
        let known = ComboBox::from_id_salt(("field", column)).selected_text(&field.name);
        known.show_ui(ui, |ui| {
            for option in &collection.fields {
                ui.selectable_value(field, option.clone(), &option.name);
            }
        });
        ui.label(type_name(&field.ty));
        return;
    }
    // The table gives an input only the width of its header.
    ui.add_sized([150.0, 28.0], TextEdit::singleline(&mut field.name));
    ui.horizontal(|ui| {
        type_picker(ui, ("type", column), &mut field.ty, choice, catalog);
        // A link has an index, and JSON cannot have one.
        if field.ty.can_have_index() && !matches!(field.ty, Type::Link(_)) {
            ui.checkbox(&mut field.indexed, "Index")
                .on_hover_text("An index makes filters and sorts on this field fast");
        }
    });
}

fn start(ctx: &Context, db: &Database, source: &Arc<Source>, plan: &Plan) -> Run {
    let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let task = {
        let (db, source, plan) = (db.clone(), Arc::clone(source), plan.clone());
        let (done, stop) = (Arc::clone(&done), Arc::clone(&stop));
        Task::start(ctx, move || {
            let progress = |count| {
                done.store(count, Ordering::Relaxed);
                !stop.load(Ordering::Relaxed)
            };
            plan.run(&db, &source, progress).map_err(|e| e.to_string())
        })
    };
    Run { task: Some(task), done, stop }
}

fn show_progress(ui: &mut Ui, run: &Run, total: usize) {
    let done = run.done.load(Ordering::Relaxed);
    let [count, all] = [done, total].map(|n| with_separators(&n.to_string()));
    let part = done as f32 / total.max(1) as f32;
    let bar = ProgressBar::new(part).fill(palette(ui).press);
    ui.add(bar.text(format!("{count} of {all} records")));
    if button(ui, icon::X, "Stop", Look::Quiet).on_hover_text("Nothing is saved").clicked() {
        run.stop.store(true, Ordering::Relaxed);
    }
    ui.ctx().request_repaint_after(Duration::from_millis(60));
}
