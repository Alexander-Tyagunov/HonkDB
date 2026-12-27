//! The export of a collection or of the result of a query, with the same steps as an import.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use eframe::egui::{Context, ScrollArea, Ui, UiBuilder, vec2};
use egui_phosphor::regular as icon;
use lobster_core::{Params, QueryOptions, Type};
use lobster_import::{Export, FileKind, Source, cell_text};

use crate::app::Action;
use crate::cloud::Cloud;
use crate::data::Database;
use crate::grid::{Grid, one_line, plain, with_separators};
use crate::steps::StepList;
use crate::task::{FILE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, problem, tabs};
use crate::values::Values;

const PREVIEW_ROWS: usize = 200;
const STEPS_WIDTH: f32 = 290.0;

const KINDS: [(FileKind, &str, &str); 4] = [
    (FileKind::Excel, "", "Excel"),
    (FileKind::Csv, "", "CSV"),
    (FileKind::Json, "", "JSON"),
    (FileKind::JsonLines, "", "JSON lines"),
];

/// The dialog.
pub struct ExportView {
    export: Export,
    values: Values,
    steps: StepList,
    preview: Option<Preview>,
    loading: Option<Task<Result<Preview, String>>>,
    is_stale: bool,
    error: Option<String>,
    run: Option<Run>,
}

struct Preview {
    table: Source,
    types: Vec<Type>,
}

/// An export that runs on another thread.
struct Run {
    task: Option<Task<Result<usize, String>>>,
    /// The rows that are done. It is only for the text, so `Relaxed` is enough.
    done: Arc<AtomicUsize>,
    /// Asks the export to stop. No other data depends on it, so `Relaxed` is enough.
    stop: Arc<AtomicBool>,
    name: String,
}

/// What the dialog wants after a frame.
pub enum Outcome {
    Open,
    Closed,
    Done(Action),
}

impl ExportView {
    /// `query` is the name of a collection, or a query.
    pub fn new(query: String, values: Values) -> Self {
        let kind = FileKind::Excel;
        Self {
            export: Export {
                query,
                params: Params::default(),
                zone: None,
                steps: Vec::new(),
                kind,
            },
            values,
            steps: StepList::default(),
            preview: None,
            loading: None,
            is_stale: true,
            error: None,
            run: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.is_stale && self.loading.is_none() && self.run.is_none()
    }

    fn load(&mut self, ctx: &Context, db: &Database) {
        if self.is_stale {
            self.is_stale = false;
            let (db, export, values) = (db.clone(), self.export.clone(), self.values.clone());
            self.loading = Some(Task::start(ctx, move || {
                let snapshot = db.read().map_err(|e| e.to_string())?;
                let rows = values.query(&snapshot, &export.query, PREVIEW_ROWS);
                let rows = rows.map_err(|e| e.to_string())?;
                let zone = values.zone_in(&snapshot);
                let table = export.preview_of(&rows, zone).map_err(|e| e.to_string())?;
                let types = table.typed_columns().into_iter().map(|column| column.ty).collect();
                Ok(Preview { table, types })
            }));
        }
        match finished(&mut self.loading) {
            Some(Ok(preview)) => (self.preview, self.error) = (Some(preview), None),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database) -> Outcome {
        self.load(ui.ctx(), db);
        let window = ui.ctx().content_rect().size();
        let size = vec2((window.x - 120.0).clamp(300.0, 980.0), (window.y - 140.0).max(240.0));
        let shown = dialog(ui.ctx(), "export").show(ui.ctx(), |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);
            self.show_content(ui, db)
        });
        // The dialog must not close while an export writes its file.
        if shown.should_close() && self.run.is_none() { Outcome::Closed } else { shown.inner }
    }

    fn show_content(&mut self, ui: &mut Ui, db: &Database) -> Outcome {
        let p = palette(ui);
        ui.label(title("Export", 22.0));
        ui.label(note(self.export.query.replace('\n', " "), p));
        if !self.values.is_empty() {
            ui.label(note("With the values and the time zone of the query", p));
        }
        ui.add_space(6.0);
        let is_running = self.run.is_some();
        ui.add_enabled_ui(!is_running, |ui| {
            tabs(ui, "export kind", &KINDS, &mut self.export.kind);
        });
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        ui.add_space(8.0);
        let mut area = ui.available_rect_before_wrap();
        area.max.y -= 52.0;
        let is_wide = area.width() > STEPS_WIDTH * 2.2;
        let (mut left, mut right) = (area, area);
        if is_wide {
            left.set_width(area.width() - STEPS_WIDTH - 16.0);
            right.set_left(left.right() + 16.0);
            ui.scope_builder(UiBuilder::new().max_rect(left).id_salt("rows"), |ui| {
                self.show_rows(ui);
            });
        }
        ui.scope_builder(UiBuilder::new().max_rect(right).id_salt("steps"), |ui| {
            ui.add_enabled_ui(!is_running, |ui| {
                let steps =
                    ScrollArea::vertical().id_salt("export steps").auto_shrink([false, true]);
                if let Some(steps) = steps.show(ui, |ui| self.steps.show(ui)).inner {
                    self.export.steps = steps;
                    self.is_stale = true;
                }
                ui.label(note("The steps change the file, and not the database.", p));
            });
        });
        ui.advance_cursor_after_rect(area);
        ui.add_space(12.0);
        self.show_buttons(ui, db)
    }

    fn show_rows(&self, ui: &mut Ui) {
        let Some(Preview { table, types }) = &self.preview else {
            ui.spinner();
            return;
        };
        let grid = Grid {
            name: "export".into(),
            columns: table.names.iter().map(String::as_str).zip(types).collect(),
            rows: table.rows.len(),
            selected: None,
            sorted: None,
        };
        grid.show(ui, |ui, row, column| {
            plain(ui, one_line(&cell_text(&table.rows[row][column])));
        });
    }

    fn show_buttons(&mut self, ui: &mut Ui, db: &Database) -> Outcome {
        let mut outcome = Outcome::Open;
        if let Some(run) = &mut self.run {
            match finished(&mut run.task) {
                Some(Ok(rows)) => {
                    let rows = with_separators(&rows.to_string());
                    let text = format!("Exported {rows} rows to {}", run.name);
                    return Outcome::Done(Action::Changed(text));
                }
                Some(Err(error)) => {
                    self.error = Some(error);
                    self.run = None;
                    return outcome;
                }
                None => {}
            }
            ui.horizontal(|ui| {
                ui.spinner();
                let done = with_separators(&run.done.load(Ordering::Relaxed).to_string());
                ui.label(format!("{done} rows"));
                if button(ui, icon::X, "Stop", Look::Quiet).clicked() {
                    run.stop.store(true, Ordering::Relaxed);
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(60));
            return outcome;
        }
        ui.horizontal(|ui| {
            let is_ready = self.error.is_none() && self.loading.is_none() && !self.is_stale;
            let save = ui.add_enabled_ui(is_ready, |ui| {
                button(ui, icon::EXPORT, "Save the file", Look::Main).clicked()
            });
            if save.inner
                && let Some(path) = self.ask_path()
            {
                self.start(ui.ctx(), db, path);
            }
            if button(ui, "", "Cancel", Look::Ghost).clicked() {
                outcome = Outcome::Closed;
            }
        });
        outcome
    }

    fn ask_path(&self) -> Option<PathBuf> {
        let end = self.export.kind.extension();
        let name = self.export.query.split('|').next().unwrap_or_default().trim();
        let dialog = rfd::FileDialog::new().add_filter(end, &[end]);
        // The dialog asks before it gives the name of a file that is there.
        dialog.set_file_name(format!("{name}.{end}")).save_file()
    }

    /// Writes the file at `path`.
    pub fn start(&mut self, ctx: &Context, db: &Database, path: PathBuf) {
        let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let task = {
            let (db, export, values) = (db.clone(), self.export.clone(), self.values.clone());
            let (done, stop) = (Arc::clone(&done), Arc::clone(&stop));
            Task::start(ctx, move || {
                write(&db, export, &values, &path, |count| {
                    done.store(count, Ordering::Relaxed);
                    !stop.load(Ordering::Relaxed)
                })
            })
        };
        self.error = None;
        self.run = Some(Run { task: Some(task.on_fault(FILE_FAULT)), done, stop, name });
    }
}

fn write(
    db: &Database,
    mut export: Export,
    values: &Values,
    path: &Path,
    progress: impl FnMut(usize) -> bool,
) -> Result<usize, String> {
    let db = match db {
        Database::File(db) => db,
        Database::Cloud(cloud) => return write_remote(cloud, &export, values, path, progress),
    };
    let snapshot = db.read().map_err(|e| e.to_string())?;
    let options = values.options(&snapshot);
    QueryOptions { params: export.params, zone: export.zone, .. } =
        options.map_err(|e| e.to_string())?;
    save_as(path, |file| {
        export.run(&snapshot, BufWriter::new(file), progress).map_err(|e| e.to_string())
    })
}

/// The same for a database on another computer. The program that connects to it writes the new file, so
/// the rows do not go through the memory of the app.
fn write_remote(
    cloud: &Cloud,
    export: &Export,
    values: &Values,
    path: &Path,
    progress: impl FnMut(usize) -> bool,
) -> Result<usize, String> {
    let part = PrivateFolder::new(part_of(path))?;
    let file = part.file();
    let rows = cloud.export(export, values, &file, progress).map_err(|e| e.to_string())?;
    fs::rename(&file, path).map_err(|e| e.to_string())?;
    Ok(rows)
}

/// A folder that only this export uses. So the app never removes a file of another program, also when it
/// does not know if its own program made the file.
struct PrivateFolder(PathBuf);

impl PrivateFolder {
    /// It is an error when something has this name.
    fn new(path: PathBuf) -> Result<Self, String> {
        #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix has a mode"))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let made = builder.create(&path);
        made.map_err(|e| not_made(&path, &e))?;
        Ok(Self(path))
    }

    fn file(&self) -> PathBuf {
        self.0.join("export")
    }
}

impl Drop for PrivateFolder {
    fn drop(&mut self) {
        // After a stop, the program can still make its file, and then it removes it too.
        for _ in 0..20 {
            let _ = fs::remove_file(self.file());
            if fs::remove_dir(&self.0).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn part_of(path: &Path) -> PathBuf {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

/// The app does not know who made the earlier part, so only a person can delete it.
fn not_made(part: &Path, error: &io::Error) -> String {
    let part = part.display();
    if error.kind() == io::ErrorKind::AlreadyExists {
        return format!(
            "Cannot create {part}, because it is there already. An export that stopped before its end can \
             leave it. Make sure that no export writes there now, delete it, and export again."
        );
    }
    format!("Cannot create {part}: {error}")
}

/// Writes a new file next to the target and then gives it the name. After an error, the earlier
/// file is as before.
pub fn save_as<T>(
    path: &Path,
    content: impl FnOnce(File) -> Result<T, String>,
) -> Result<T, String> {
    let part = part_of(path);
    let file = create(&part).map_err(|e| not_made(&part, &e))?;
    let result = content(file).and_then(|done| {
        fs::rename(&part, path).map_err(|e| e.to_string())?;
        Ok(done)
    });
    if result.is_err() {
        // This export made the file, and it is not complete.
        let _ = fs::remove_file(&part);
    }
    result
}

/// Other users of the computer must not read the data.
fn create(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn an_export_removes_only_its_own_part() {
        let dir = std::env::temp_dir().join(format!("lobster-part-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = part_of(&dir.join("a.csv"));
        let part = PrivateFolder::new(path.clone()).unwrap();
        fs::write(part.file(), "1").unwrap();
        assert!(PrivateFolder::new(path.clone()).is_err());
        assert!(part.file().exists());
        drop(part);
        assert!(!path.exists());

        fs::write(&path, "of another program").unwrap();
        for error in [
            PrivateFolder::new(path.clone()).err().unwrap(),
            save_as(&dir.join("a.csv"), |_| Ok(())).unwrap_err(),
        ] {
            assert!(error.contains("a.csv.part, because it is there already"), "{error}");
            assert!(error.contains("delete it, and export again"), "{error}");
        }
        let missing = PrivateFolder::new(dir.join("none/a.part")).err().unwrap();
        assert!(!missing.contains("delete"), "{missing}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "of another program");
        fs::remove_dir_all(dir).unwrap();
    }
}
