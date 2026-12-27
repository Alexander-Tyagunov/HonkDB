//! The export of a chart: a picture, a drawing, a web page, its numbers, a live view or a live frame.
//!
//! The dialog lists the fields that leave the database. A file has only what the chart shows.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{Context, Id, Label, RichText, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{InputError, Value};
use lobster_plot::{
    Framed, Kind, MAX_FILE, MAX_RECORDS_FILE, NOT_PROTECTED, Numbers, Shape, Source, Table, cloud,
    cloud_embed_code, cloud_page, embed_code, file_name, page, scale, short_name, solid_embed_code,
    solid_page, sort_rows, svg,
};

use crate::export::save_as;
use crate::frame::FrameForm;
use crate::live::LiveViews;
use crate::live::form::{self, ViewForm};
use crate::task::{FILE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, caption, dialog, problem, tabs};
use crate::{paint, shot, zones};

/// The size of an SVG file. A program can show it larger without a loss.
const SVG: (u32, u32) = (960, 540);
const WIDTH: f32 = 560.0;

/// A chart that a person wants to export.
pub struct Picture {
    /// The place on the screen, see [`shot::frame`].
    pub id: Id,
    pub title: String,
    pub data: Data,
    /// What a person cannot do with this chart.
    pub note: Option<&'static str>,
    /// The settings for a live frame, when the chart has them.
    pub shows: Option<Framed>,
}

/// The numbers of a chart.
pub enum Data {
    /// A flat chart.
    Flat(Shape),
    /// The same for a 3D view, which has no drawing without its angle.
    Solid(Shape),
    /// The 3D view of single records: one row for each point, and the view itself.
    Points { table: Table<'static>, cloud: cloud::Picture },
}

/// The name of a chart on the screen.
pub fn picture_id(title: &str, query: &str) -> Id {
    Id::unique(("picture", title, query))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Png,
    Svg,
    /// A web page. That of a 3D view has a script, so that a reader can turn it.
    Html,
    Csv,
    /// Not a file, but a page that updates itself for other people.
    View,
    /// Not a file with numbers, but the settings for a chart that reads them again.
    Frame,
}

impl FileType {
    fn end(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Html => "html",
            Self::Csv => "csv",
            Self::View | Self::Frame => "json",
        }
    }
}

/// The dialog.
pub struct ShareView {
    /// The thread that writes a file has it too.
    picture: Arc<Picture>,
    /// The names of all fields in the files.
    fields: Vec<String>,
    pub file: FileType,
    pub numbers: Numbers,
    pub view: Option<ViewForm>,
    pub frame: Option<FrameForm>,
    saving: Option<Task<Result<String, String>>>,
    error: Option<String>,
}

/// What the dialog wants after a frame.
pub enum Outcome {
    Open,
    Closed,
    /// There is a new live view.
    Published,
    /// The file is there. The text says so.
    Saved(String),
}

impl Picture {
    fn table(&self, numbers: Numbers) -> Table<'_> {
        match &self.data {
            Data::Flat(shape) | Data::Solid(shape) => shape.table(numbers),
            Data::Points { table, .. } if numbers == Numbers::Exact => table.clone(),
            Data::Points { table, .. } => {
                let mut table = table.clone();
                for value in table.rows.iter_mut().flatten() {
                    if let Value::Float(number) = value {
                        *number = scale::rounded(*number);
                    }
                }
                sort_rows(&mut table.rows);
                table
            }
        }
    }

    /// The text of a drawing or of a web page.
    fn text(&self, file: FileType) -> Result<String, InputError> {
        let day = zones::local().today();
        match &self.data {
            Data::Flat(shape) if file == FileType::Svg => svg(shape, SVG.0, SVG.1),
            Data::Flat(shape) => page(shape, day),
            Data::Solid(shape) => solid_page(shape, day),
            Data::Points { cloud, .. } => cloud_page(cloud, day),
        }
    }

    fn write_csv(&self, file: File, numbers: Numbers) -> Result<usize, InputError> {
        let is_of_points = matches!(self.data, Data::Points { .. });
        let most = if is_of_points { MAX_RECORDS_FILE } else { MAX_FILE };
        self.table(numbers).write_csv(BufWriter::new(file), most)
    }

    /// Says that a file has the values of single records.
    fn warning(&self) -> Option<String> {
        match &self.data {
            Data::Flat(shape) | Data::Solid(shape) => shape.warning(),
            Data::Points { cloud, .. } => Some(cloud.warning()),
        }
    }

    fn fields(&self) -> Vec<String> {
        let names = |table: &Table<'_>| table.columns.iter().map(|c| c.name.clone()).collect();
        match &self.data {
            Data::Flat(shape) | Data::Solid(shape) => names(&shape.table(Numbers::Shown)),
            Data::Points { table, .. } => names(table),
        }
    }
}

impl ShareView {
    /// `has_views` says if the database can have live views.
    pub fn new(mut picture: Picture, has_views: bool) -> Self {
        let shows = picture.shows.take();
        let view = shows.as_ref().filter(|_| has_views);
        let view = view.and_then(|shows| view_form(&picture.title, shows));
        let is_heatmap =
            matches!(&shows, Some(Framed::Plot { plot, .. }) if plot.kind == Kind::Heatmap);
        // Only a frame can show blocks in 3D. Its program does not run on Windows.
        let shows = shows.filter(|_| cfg!(unix) && (view.is_none() || is_heatmap));
        Self {
            view,
            frame: shows.map(|shows| FrameForm::new(&picture.title, shows)),
            fields: picture.fields(),
            picture: Arc::new(picture),
            file: FileType::Png,
            numbers: Numbers::Shown,
            saving: None,
            error: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.saving.is_none() && self.view.as_ref().is_none_or(ViewForm::is_ready)
    }

    pub fn show(&mut self, ui: &mut Ui, live: &mut LiveViews) -> Outcome {
        match finished(&mut self.saving) {
            Some(Ok(message)) => return Outcome::Saved(message),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let shown = dialog(ui.ctx(), "share").show(ui.ctx(), |ui| {
            ui.set_width(WIDTH.min(ui.ctx().content_rect().width() - 80.0));
            self.show_content(ui, live)
        });
        // The dialog must not close while it writes a file or publishes.
        let is_ready = self.saving.is_none() && self.view.as_ref().is_none_or(ViewForm::is_ready);
        if shown.should_close() && is_ready { Outcome::Closed } else { shown.inner }
    }

    fn show_content(&mut self, ui: &mut Ui, live: &mut LiveViews) -> Outcome {
        let p = palette(ui);
        ui.label(title("Export a chart", 22.0));
        ui.label(note(short_name(&self.picture.title), p));
        ui.add_space(6.0);
        let mut files = vec![(FileType::Png, icon::FILE_PNG, "Picture")];
        if let Data::Flat(_) = self.picture.data {
            files.push((FileType::Svg, icon::FILE_SVG, "Drawing"));
        }
        files.push((FileType::Html, icon::FILE_HTML, "Web page"));
        files.push((FileType::Csv, icon::FILE_CSV, "Numbers"));
        if self.view.is_some() {
            files.push((FileType::View, icon::BROADCAST, "Live view"));
        }
        if self.frame.is_some() {
            files.push((FileType::Frame, icon::FRAME_CORNERS, "Live frame"));
        }
        tabs(ui, "share file", &files, &mut self.file);
        ui.add_space(8.0);
        if let (FileType::View, Some(view)) = (self.file, &mut self.view) {
            return show_view(ui, live, view);
        }
        if let (FileType::Frame, Some(frame)) = (self.file, &mut self.frame) {
            return if frame.show(ui) { Outcome::Closed } else { Outcome::Open };
        }
        match (self.file, &self.picture.data) {
            (FileType::Png, Data::Flat(_)) => {
                ui.label("A PNG file with the chart as it is in the window now.");
            }
            (FileType::Png, _) => {
                ui.label("A PNG file with the view from its angle in the window now.");
            }
            (FileType::Svg, Data::Flat(shape)) => {
                ui.label("An SVG file. It stays sharp at each size.");
                paint::show(ui, shape, "share", 240.0);
            }
            (FileType::Html, Data::Flat(shape)) => show_page(ui, shape),
            (FileType::Html, Data::Solid(shape)) => show_solid_page(ui, shape),
            (FileType::Html, Data::Points { cloud, .. }) => show_cloud_page(ui, cloud),
            _ => {
                ui.label("A CSV file with one row for each number of the chart.");
                let rounded = "Rounded numbers, as the chart shows them";
                ui.scope(|ui| {
                    // The line around a circle without a mark is too weak in the dark theme.
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.bg_stroke.color = widgets.inactive.fg_stroke.color;
                    ui.radio_value(&mut self.numbers, Numbers::Shown, rounded);
                    ui.radio_value(&mut self.numbers, Numbers::Exact, "Exact numbers");
                });
                if let Some(text) = self.numbers.note() {
                    ui.label(note(format!("{text}."), p));
                }
            }
        }
        if let Some(text) = self.picture.note {
            ui.label(note(text, p));
        }
        ui.add_space(10.0);
        caption(ui, "These fields leave the database");
        ui.label(self.fields.join(", "));
        if let Some(text) = self.picture.warning() {
            ui.label(title(text, 14.0));
        }
        ui.label(note(NOT_PROTECTED, p));
        // Now, and not after the choice of a file name.
        let is_too_large = self.file == FileType::Png && !shot::fits(ui.ctx(), self.picture.id);
        if is_too_large {
            problem(ui, shot::TOO_LARGE);
        }
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        ui.add_space(12.0);
        self.show_buttons(ui, !is_too_large)
    }

    fn show_buttons(&mut self, ui: &mut Ui, can_save: bool) -> Outcome {
        if self.saving.is_some() {
            ui.spinner();
            return Outcome::Open;
        }
        let mut outcome = Outcome::Open;
        ui.horizontal(|ui| {
            let save = ui.add_enabled_ui(can_save, |ui| {
                button(ui, icon::EXPORT, "Save the file", Look::Main).clicked()
            });
            if save.inner
                && let Some(path) = self.ask_path()
            {
                outcome = self.save(ui.ctx(), path);
            }
            if button(ui, "", "Cancel", Look::Ghost).clicked() {
                outcome = Outcome::Closed;
            }
        });
        outcome
    }

    fn ask_path(&self) -> Option<PathBuf> {
        let end = self.file.end();
        let dialog = rfd::FileDialog::new().add_filter(end, &[end]);
        // The dialog asks before it gives the name of a file that is there.
        dialog.set_file_name(file_name(&self.picture.title, end)).save_file()
    }

    /// Writes the file at `path`. A PNG file needs the window, so the dialog closes before it.
    pub fn save(&mut self, ctx: &Context, path: PathBuf) -> Outcome {
        self.error = None;
        let (picture, file, numbers) = (Arc::clone(&self.picture), self.file, self.numbers);
        let task = match file {
            FileType::Png => {
                shot::start(ctx, picture.id, path);
                return Outcome::Closed;
            }
            FileType::Svg | FileType::Html => Task::start(ctx, move || {
                let text = picture.text(file).map_err(|error| error.to_string())?;
                write(&path, text.as_bytes())
            }),
            FileType::Csv => Task::start(ctx, move || {
                let rows = |file: File| picture.write_csv(file, numbers);
                save_as(&path, |file| rows(file).map_err(|error| error.to_string()))?;
                Ok(saved(&path))
            }),
            // Their forms have buttons of their own.
            FileType::View | FileType::Frame => return Outcome::Open,
        };
        self.saving = Some(task.on_fault(FILE_FAULT));
        Outcome::Open
    }
}

/// The form for a live view of this chart, when it can be one.
fn view_form(title: &str, shows: &Framed) -> Option<ViewForm> {
    let Framed::Plot { plot, .. } = shows else { return None };
    let Source::Collection(collection) = &plot.source else { return None };
    plot.public_error().is_none().then(|| ViewForm::new(title, collection.clone(), plot))
}

fn show_view(ui: &mut Ui, live: &mut LiveViews, view: &mut ViewForm) -> Outcome {
    ui.label(
        "A web page for other people that updates itself. They need its link, and no account.",
    );
    ui.add_space(6.0);
    match live.show_new(ui, view) {
        form::Outcome::Open => Outcome::Open,
        form::Outcome::Closed => Outcome::Closed,
        form::Outcome::Done => Outcome::Published,
    }
}

/// What the web page is, and how to put it into another page.
fn show_page(ui: &mut Ui, shape: &Shape) {
    ui.label(
        "A web page with the chart, its rounded numbers at the pointer and a table of them. It has \
         no script, and it loads nothing from the internet.",
    );
    paint::show(ui, shape, "share", 200.0);
    show_embedding(ui, embed_code(shape));
}

/// The same for the page of a 3D view.
fn show_solid_page(ui: &mut Ui, shape: &Shape) {
    ui.label(
        "A web page with the 3D view, which a reader can turn, and a table of its rounded numbers. \
         It has a script of its own, and it loads nothing from the internet.",
    );
    show_embedding(ui, solid_embed_code(shape));
}

/// The page of the 3D view of single records.
fn show_cloud_page(ui: &mut Ui, cloud: &cloud::Picture) {
    ui.label(
        "A web page with the 3D view, which a reader can turn. It has a script of its own, and it \
         loads nothing from the internet.",
    );
    ui.label("Numbers are rounded, dates are exact, and no record has its id in the file.");
    show_embedding(ui, cloud_embed_code(cloud));
}

fn show_embedding(ui: &mut Ui, code: String) {
    let p = palette(ui);
    ui.label("You cannot take back a page that you shared. Its numbers stay as they are now.");
    ui.add_space(6.0);
    caption(ui, "To show it in your own website, put the file there and use this code");
    ui.add(Label::new(RichText::new(&code).monospace().color(p.muted)).wrap());
    if button(ui, icon::COPY, "Copy the code", Look::Quiet).clicked() {
        ui.ctx().copy_text(code);
    }
}

/// Writes a complete file, and says so.
pub fn write(path: &Path, bytes: &[u8]) -> Result<String, String> {
    save_as(path, |mut file: File| file.write_all(bytes).map_err(|e| e.to_string()))?;
    Ok(saved(path))
}

fn saved(path: &Path) -> String {
    format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy())
}
