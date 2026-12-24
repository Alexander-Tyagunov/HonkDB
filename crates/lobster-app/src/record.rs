//! One record in the side panel: read, follow links, change, add and delete.

use std::collections::HashMap;
use std::path::Path;
use std::{fs, io};

use eframe::egui::{Align, ComboBox, Label, Layout, Response, RichText, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{
    Choices, Collection, Database, Field, File, QueryOptions, Snapshot, Type, Value, Zone,
    write_copy,
};

use crate::app::Action;
use crate::grid::{self, record_name, with_separators};
use crate::history;
use crate::schema::type_name;
use crate::theme::{palette, title};
use crate::ui::{Look, button, icon_button, problem};

/// The record in the panel, and the changes that are not saved.
pub struct RecordPanel {
    pub collection: String,
    /// `None` is a new record.
    pub id: Option<u64>,
    /// The records that led here through links.
    trail: Vec<(String, u64)>,
    /// One text for each field while the user edits.
    draft: Option<Vec<String>>,
    /// The record as the form knows it. A new record has nothing here.
    start: Start,
    /// The record changed while the user edited, so the form also shows what is saved now.
    is_changed: bool,
    /// The new files of the draft by the position of the field. `None` removes the file.
    files: HashMap<usize, Option<File>>,
    /// The file that the user wants to save on the disk.
    wanted: Option<File>,
    asks_delete: bool,
    error: Option<String>,
    /// The change that could not be taken back, and why.
    undo_error: Option<(u64, String)>,
}

/// The text and the value of each field that the user saw before an edit. The text tells what the user
/// changed. The value tells what somebody else changed, also a file with the same name and size.
type Start = Vec<(String, Value<'static>)>;

/// The result of [`save`].
#[derive(Debug, PartialEq)]
enum Saved {
    Done(u64),
    /// The record is not as the form knows it, and nothing is saved. These are its values now.
    Changed(Vec<Value<'static>>),
    /// Somebody deleted the record.
    Gone,
}

/// What the panel asks for.
#[derive(Default)]
pub struct PanelAnswer {
    pub actions: Vec<Action>,
    pub close: bool,
}

impl RecordPanel {
    pub fn new(collection: String, id: u64) -> Self {
        Self {
            collection,
            id: Some(id),
            trail: Vec::new(),
            draft: None,
            start: Start::new(),
            is_changed: false,
            files: HashMap::new(),
            wanted: None,
            asks_delete: false,
            error: None,
            undo_error: None,
        }
    }

    /// Starts a new record. Its fields have their default values.
    pub fn add(collection: &Collection, zone: Zone) -> Self {
        let mut panel = Self::new(collection.name.clone(), 0);
        panel.id = None;
        let text = |field: &Field| match field.default_now(zone) {
            Ok(Value::Null) | Err(_) => String::new(),
            Ok(value) => grid::text(&value, zone),
        };
        panel.draft = Some(collection.fields.iter().map(text).collect());
        panel
    }

    /// Goes to another record and remembers this one for the way back.
    pub fn follow(&mut self, collection: String, id: u64) {
        if self.id == Some(id) && self.collection == collection {
            return;
        }
        let mut next = Self::new(collection, id);
        next.trail = std::mem::take(&mut self.trail);
        if let Some(id) = self.id {
            next.trail.push((std::mem::take(&mut self.collection), id));
        }
        *self = next;
    }

    /// Returns `true` while there are changes that are not saved.
    pub fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    /// Starts an edit with the values that the user sees.
    fn edit(&mut self, values: &[Value<'_>], zone: Zone) {
        let field = |value: &Value<'_>| (grid::text(value, zone), value.clone().into_owned());
        self.start = values.iter().map(field).collect();
        self.draft = Some(self.start.iter().map(|(text, _)| text.clone()).collect());
        self.is_changed = false;
        self.files.clear();
        self.error = None;
    }

    /// Goes on with the values that are saved now. What the user edited stays in the form.
    fn take_values(&mut self, now: Vec<Value<'static>>, zone: Zone) {
        let Some(draft) = &mut self.draft else { return };
        let now: Start = now.into_iter().map(|value| (grid::text(&value, zone), value)).collect();
        for (f, (text, (new, _))) in draft.iter_mut().zip(&now).enumerate() {
            if !is_edited(f, text, &self.start, &self.files) {
                text.clone_from(new);
            }
        }
        self.start = now;
        self.is_changed = true;
    }

    /// Tells the user why another record does not open.
    pub fn warn_unsaved(&mut self) {
        self.error = Some("Save or discard these changes first.".into());
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> PanelAnswer {
        let mut answer = PanelAnswer::default();
        let Ok(schema) = snapshot.catalog().collection(&self.collection) else {
            answer.close = true;
            return answer;
        };
        self.show_head(ui, snapshot, &mut answer);
        ui.add_space(4.0);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.draft.is_some() {
                self.show_form(ui, db, snapshot, schema, &mut answer);
            } else if let Some(id) = self.id {
                match snapshot.get(&self.collection, id) {
                    Ok(Some(record)) => {
                        let values: Vec<Value<'_>> = schema
                            .fields
                            .iter()
                            .map(|f| record.value(&f.name).unwrap_or(Value::Null))
                            .collect();
                        self.show_fields(ui, snapshot, schema, &values, &mut answer);
                        self.save_file(snapshot, &mut answer);
                        self.show_inbound(ui, snapshot, id, &mut answer);
                        self.show_buttons(ui, db, snapshot, &values, id, &mut answer);
                    }
                    Ok(None) => {
                        ui.label("This record does not exist anymore.");
                    }
                    Err(error) => {
                        problem(ui, &error.to_string());
                    }
                }
            }
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            if let Some(id) = self.id.filter(|_| self.draft.is_none()) {
                let record = (self.collection.as_str(), id);
                let (error, actions) = (&mut self.undo_error, &mut answer.actions);
                history::show_record(ui, db, snapshot, record, error, actions);
            }
        });
        answer
    }

    fn show_head(&mut self, ui: &mut Ui, snapshot: &Snapshot, answer: &mut PanelAnswer) {
        let muted = palette(ui).muted;
        ui.horizontal(|ui| {
            if let Some((collection, id)) = self.trail.last().cloned() {
                let name = record_name(snapshot, &collection, id as i64);
                if button(ui, icon::ARROW_LEFT, &format!("Back to {name}"), Look::Quiet).clicked() {
                    self.trail.pop();
                    let mut back = Self::new(collection, id);
                    back.trail = std::mem::take(&mut self.trail);
                    *self = back;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                answer.close = icon_button(ui, icon::X, "Close").clicked();
            });
        });
        ui.add_space(6.0);
        match self.id {
            Some(id) => {
                ui.label(title(record_name(snapshot, &self.collection, id as i64), 22.0));
                ui.colored_label(muted, format!("Record {id} in {}", self.collection));
            }
            None => {
                ui.label(title(format!("New record in {}", self.collection), 22.0));
            }
        }
    }

    fn show_fields(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        schema: &Collection,
        values: &[Value<'_>],
        answer: &mut PanelAnswer,
    ) {
        let p = palette(ui);
        let stored = schema.fields.iter().map(|field| (field.name.as_str(), &field.ty));
        let computed = snapshot.catalog().computed_columns(schema).unwrap_or_default();
        let id = self.id.unwrap_or_default();
        let more = snapshot.computed_values(&self.collection, id).unwrap_or_default();
        let columns = stored.chain(computed.iter().map(|c| (c.name.as_str(), &c.ty)));
        for ((name, ty), value) in columns.zip(values.iter().chain(&more)) {
            ui.add_space(7.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(name).small().color(p.muted));
            if value.is_null() {
                ui.colored_label(p.muted, "Empty");
            } else if let Value::File(file) = value {
                ui.horizontal(|ui| {
                    let text = format!("Save a copy of {name}");
                    if icon_button(ui, icon::DOWNLOAD_SIMPLE, &text).clicked() {
                        self.wanted = Some((**file).clone());
                    }
                    ui.add(Label::new(RichText::new(file.to_string()).size(15.0)).truncate());
                });
            } else if matches!(ty, Type::Link(_)) {
                answer.actions.extend(grid::cell(ui, snapshot, value, ty));
            } else {
                let text = match ty {
                    Type::Money(currency) => {
                        format!("{} {currency}", with_separators(&value.show(ty)))
                    }
                    _ => grid::text(value, grid::zone(snapshot)),
                };
                ui.label(RichText::new(text).size(15.0));
            }
        }
    }

    /// Asks for a place on the disk and writes the wanted file. The app never opens a file, because
    /// it can come from anyone.
    fn save_file(&mut self, snapshot: &Snapshot, answer: &mut PanelAnswer) {
        let Some(file) = self.wanted.take() else { return };
        let Some(path) = rfd::FileDialog::new().set_file_name(file.name()).save_file() else {
            return;
        };
        let result = snapshot.content(&file).map_err(|error| error.to_string());
        match result.and_then(|bytes| replace_with(&path, &bytes).map_err(|e| e.to_string())) {
            Ok(()) => {
                self.error = None;
                answer.actions.push(Action::Changed(format!("Saved {file} on the disk")));
            }
            Err(error) => self.error = Some(format!("Cannot save {}: {error}", file.name())),
        }
    }

    /// Shows how many records link to this one.
    fn show_inbound(&self, ui: &mut Ui, snapshot: &Snapshot, id: u64, answer: &mut PanelAnswer) {
        let mut is_first = true;
        for collection in &snapshot.catalog().collections {
            for field in &collection.fields {
                if field.ty != Type::Link(self.collection.clone()) {
                    continue;
                }
                let filter = format!("{} = {id}", field.name);
                let query = format!("{} | where {filter} | agg n = count()", collection.name);
                let Ok(result) = snapshot.query(&query, &QueryOptions::default()) else { continue };
                let count = result
                    .rows
                    .first()
                    .map(|row| grid::text(&row[0], Zone::UTC))
                    .unwrap_or_default();
                if std::mem::take(&mut is_first) {
                    ui.add_space(14.0);
                    ui.label(title("Linked from", 15.0));
                }
                let text = format!("{}: {}", collection.name, with_separators(&count));
                let hover = format!("{} where {filter}", collection.name);
                if ui.link(text).on_hover_text(hover).clicked() {
                    let collection = collection.name.clone();
                    answer.actions.push(Action::Browse { collection, filter });
                }
            }
        }
    }

    fn show_buttons(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        snapshot: &Snapshot,
        values: &[Value<'_>],
        id: u64,
        answer: &mut PanelAnswer,
    ) {
        let has_history = snapshot.catalog().history.is_some();
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if self.asks_delete {
                ui.label(if has_history {
                    "Delete this record? You can take it back in the history."
                } else {
                    "Delete this record for good?"
                });
            } else {
                if button(ui, icon::PENCIL_SIMPLE, "Edit", Look::Quiet).clicked() {
                    self.edit(values, grid::zone(snapshot));
                }
                self.asks_delete = button(ui, icon::TRASH, "Delete", Look::Ghost).clicked();
            }
        });
        if self.asks_delete {
            ui.horizontal(|ui| {
                let is_delete = button(ui, icon::TRASH, "Delete record", Look::Danger).clicked();
                let is_purge = has_history
                    && button(ui, "", "Delete for ever", Look::Ghost)
                        .on_hover_text("Also removes its history. No one can take this back.")
                        .clicked();
                if is_delete || is_purge {
                    self.asks_delete = false;
                    match delete(db, &self.collection, id, is_purge) {
                        Ok(()) => {
                            answer.close = true;
                            let message = format!("Deleted record {id} from {}", self.collection);
                            answer.actions.push(Action::Changed(message));
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if button(ui, "", "Keep it", Look::Quiet).clicked() {
                    self.asks_delete = false;
                }
            });
        }
    }

    fn show_form(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        snapshot: &Snapshot,
        schema: &Collection,
        answer: &mut PanelAnswer,
    ) {
        let p = palette(ui);
        let Some(draft) = &mut self.draft else { return };
        for (f, (field, text)) in schema.fields.iter().zip(draft.iter_mut()).enumerate() {
            ui.add_space(5.0);
            let needed = if field.required { ", required" } else { "" };
            let label =
                format!("{}  ({}{needed})", field.name, type_name(&field.ty).to_lowercase());
            let label = ui.label(RichText::new(label).small().color(p.muted));
            if self.is_changed
                && is_edited(f, text, &self.start, &self.files)
                && let Some((now, _)) = self.start.get(f)
            {
                let now = if now.is_empty() { "nothing" } else { now.as_str() };
                ui.colored_label(p.muted, format!("Saved now: {now}"));
            }
            if field.auto.is_some() {
                let number = if text.is_empty() { "Gets the next number" } else { text.as_str() };
                ui.label(number).labelled_by(label.id);
                continue;
            }
            if field.ty == Type::File {
                let error = file_picker(ui, &field.name, f, text, &mut self.files);
                if let Some(error) = error {
                    self.error = Some(error);
                }
                continue;
            }
            if let Type::Choice(choices) = &field.ty {
                choice_picker(ui, &field.name, choices, text).labelled_by(label.id);
                continue;
            }
            let long = field.ty == Type::Json || text.contains('\n');
            let input = if long { TextEdit::multiline(text) } else { TextEdit::singleline(text) };
            let hint = match &field.ty {
                _ if self.id.is_none() && field.default_expression.is_some() => {
                    let expression = field.default_expression.as_deref().unwrap_or_default();
                    format!("Calculated: {expression}")
                }
                Type::Date => "2025-01-31".into(),
                Type::Timestamp => "2025-01-31 10:30".into(),
                Type::Appointment => "2027-05-03 09:00 Europe/Paris".into(),
                Type::Bool => "true or false".into(),
                Type::Link(target) => format!("the id of a record in {target}"),
                _ => String::new(),
            };
            ui.add(input.hint_text(hint).desired_width(f32::INFINITY)).labelled_by(label.id);
            if text.is_empty() {
                continue;
            }
            match (Value::from_text(text, &field.ty, grid::zone(snapshot)), &field.ty) {
                (Ok(Value::Int(id)), Type::Link(target)) => {
                    ui.colored_label(p.muted, record_name(snapshot, target, id));
                }
                (Err(error), _) => {
                    problem(ui, &error.to_string());
                }
                _ => {}
            }
        }
        ui.add_space(14.0);
        let draft = draft.clone();
        ui.horizontal(|ui| {
            // Red: these changes are not saved yet.
            let text = if self.id.is_some() { "Save changes" } else { "Add record" };
            if button(ui, icon::CHECK, text, Look::Danger).clicked() {
                match save(db, schema, self.id, &draft, &self.start, &self.files) {
                    Ok(Saved::Done(id)) => {
                        let message = format!("Saved record {id} in {}", schema.name);
                        answer.actions.push(Action::Changed(message));
                        self.id = Some(id);
                        self.draft = None;
                        self.files.clear();
                        self.error = None;
                    }
                    Ok(Saved::Changed(now)) => {
                        self.take_values(now, grid::zone(snapshot));
                        self.error = Some(CHANGED.into());
                    }
                    Ok(Saved::Gone) => self.error = Some(GONE.into()),
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            if button(ui, "", "Discard", Look::Quiet).clicked() {
                self.draft = None;
                self.files.clear();
                self.error = None;
                answer.close = self.id.is_none();
            }
        });
    }
}

/// Shows the file of a field, and buttons for another one or none. `text` is its name and size.
fn file_picker(
    ui: &mut Ui,
    name: &str,
    f: usize,
    text: &mut String,
    files: &mut HashMap<usize, Option<File>>,
) -> Option<String> {
    let mut error = None;
    ui.add(Label::new(if text.is_empty() { "No file" } else { text.as_str() }).truncate());
    ui.horizontal(|ui| {
        if button(ui, icon::PAPERCLIP, &format!("Choose {name}"), Look::Quiet).clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            match File::from_disk(&path, None, None) {
                Ok(file) => {
                    *text = file.to_string();
                    files.insert(f, Some(file));
                }
                Err(why) => error = Some(format!("Cannot use this file: {why}")),
            }
        }
        if !text.is_empty() && icon_button(ui, icon::X, &format!("Remove {name}")).clicked() {
            text.clear();
            files.insert(f, None);
        }
    });
    error
}

/// Selects one of the choices, or no value.
fn choice_picker(ui: &mut Ui, name: &str, choices: &Choices, text: &mut String) -> Response {
    let shown = if text.is_empty() { "Empty" } else { text.as_str() }.to_owned();
    let picker = ComboBox::from_id_salt(("choice", name)).width(ui.available_width());
    let options = |ui: &mut Ui| {
        ui.selectable_value(text, String::new(), "Empty");
        for choice in choices.names() {
            ui.selectable_value(text, choice.to_owned(), choice);
        }
    };
    picker.selected_text(shown).show_ui(ui, options).response
}

const CHANGED: &str = "Nothing was saved: this record changed while you edited it. The form shows \
    what is saved now. Save again to replace it with your edits, or discard them.";
const GONE: &str = "Nothing was saved: this record was deleted while you edited it.";

/// Returns `true` when the user changed the field. In a new record, that is each field.
fn is_edited(f: usize, text: &str, start: &Start, files: &HashMap<usize, Option<File>>) -> bool {
    files.contains_key(&f) || start.get(f).is_none_or(|(old, _)| old != text)
}

/// Saves the fields that the user changed. An empty text is null.
///
/// The comparison with `start` is in the write transaction, so nobody can change the record between
/// the comparison and the commit.
fn save(
    db: &Database,
    schema: &Collection,
    id: Option<u64>,
    draft: &[String],
    start: &Start,
    files: &HashMap<usize, Option<File>>,
) -> lobster_core::Result<Saved> {
    let zone = db.read()?.catalog().zone()?;
    let mut changes = Vec::with_capacity(draft.len());
    for (f, (field, text)) in schema.fields.iter().zip(draft).enumerate() {
        if !is_edited(f, text, start, files) {
            continue;
        }
        let value = if field.ty == Type::File {
            let file = files.get(&f).cloned().flatten();
            file.map_or(Value::Null, |file| Value::File(Box::new(file)))
        } else if text.is_empty() {
            Value::Null
        } else {
            Value::from_text(text, &field.ty, zone)?
        };
        changes.push((f, value));
    }
    let mut writer = db.write()?;
    writer.sign(history::BY, None);
    let id = match id {
        Some(id) => {
            let Some(record) = writer.full_record(&schema.name, id)? else {
                return Ok(Saved::Gone);
            };
            // The computed fields come after the stored ones.
            let now = record.into_iter().take(schema.fields.len()).map(|(_, value)| value);
            let now: Vec<_> = now.collect();
            if !now.iter().eq(start.iter().map(|(_, value)| value)) {
                return Ok(Saved::Changed(now));
            }
            writer.update(&schema.name, id, &changes)?;
            id
        }
        None => {
            let mut values: Vec<_> = changes.into_iter().map(|(_, value)| value).collect();
            writer.calculate_defaults(&schema.name, &mut values, |f| !draft[f].is_empty())?;
            writer.insert(&schema.name, None, &values)?
        }
    };
    writer.commit()?;
    Ok(Saved::Done(id))
}

fn delete(db: &Database, collection: &str, id: u64, is_purge: bool) -> lobster_core::Result<()> {
    let mut writer = db.write()?;
    writer.sign(history::BY, None);
    if is_purge {
        writer.purge(collection, id)?;
    } else {
        writer.delete(collection, id)?;
    }
    writer.commit()
}

/// The dialog asked before it gave the name of a file that exists. That file stays until all of the
/// new one is on the disk.
fn replace_with(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let part = path.with_file_name(name);
    let result = write_copy(&part, content).and_then(|()| fs::rename(&part, path));
    // A file of this name that was there before is not ours.
    if result.as_ref().is_err_and(|error| error.kind() != io::ErrorKind::AlreadyExists) {
        let _ = fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

    use super::*;

    /// The form after a click on "Edit".
    fn open(db: &Database, collection: &str, id: u64) -> RecordPanel {
        let snapshot = db.read().unwrap();
        let record = snapshot.get(collection, id).unwrap().unwrap();
        let schema = snapshot.catalog().collection(collection).unwrap();
        let values: Vec<_> =
            schema.fields.iter().map(|field| record.value(&field.name).unwrap()).collect();
        let mut panel = RecordPanel::new(collection.into(), id);
        panel.edit(&values, Zone::UTC);
        panel
    }

    #[test]
    fn a_file_stays_until_the_user_changes_it() {
        let dir =
            std::env::temp_dir().join(format!("lobster-app-save-file-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.pdf"), "one").unwrap();
        let db = Database::create(dir.join("a.lobster")).unwrap();
        let fields = vec![Field::new("name", Type::String), Field::new("scan", Type::File)];
        db.change(move |writer| writer.create_collection("bills", fields.clone())).unwrap();
        let schema = db.read().unwrap().catalog().collection("bills").unwrap().clone();
        let scan = |id| {
            let snapshot = db.read().unwrap();
            let file = snapshot.file("bills", id, "scan").ok()?;
            Some((file.to_string(), snapshot.content(&file).unwrap()))
        };
        let one = File::from_disk(&dir.join("a.pdf"), None, None).unwrap();
        let shown = one.to_string();
        let draft = |name: &str| [name.to_owned(), shown.clone()];
        let new = HashMap::from([(1, Some(one.clone()))]);
        let saved = save(&db, &schema, None, &draft("a"), &Start::new(), &new).unwrap();
        let Saved::Done(id) = saved else { panic!("{saved:?}") };
        let change = |name: &str, files: &HashMap<usize, Option<File>>| {
            let start = open(&db, "bills", id).start;
            save(&db, &schema, Some(id), &draft(name), &start, files).unwrap()
        };
        assert_eq!(change("b", &HashMap::new()), Saved::Done(id));
        assert_eq!(scan(id), Some(("a.pdf (3 bytes)".into(), b"one".to_vec())));
        assert_eq!(change("b", &HashMap::from([(1, None)])), Saved::Done(id));
        assert_eq!(scan(id), None);
        db.check().unwrap();

        // A copy on the disk is only for this user, also in place of an earlier file.
        let copy = dir.join("a.pdf");
        replace_with(&copy, b"two").unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"two");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!dir.join("a.pdf.part").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
