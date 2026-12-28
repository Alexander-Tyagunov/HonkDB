//! One record in the side panel: read, follow links, change, add and delete.

use std::borrow::Cow;
use std::collections::HashMap;

use eframe::egui::{
    Align, Label, Layout, Rect, Response, RichText, ScrollArea, Stroke, TextEdit, Ui, vec2,
};
use egui_phosphor::regular as icon;
use honk_core::{
    AFTER_PURGE, Catalog, Choices, Collection, Field, File, QueryOptions, Type, Value, Zone,
};

use crate::app::Action;
use crate::cited::{Citation, Cited};
use crate::data::{Database, Snapshot};
use crate::grid::{self, record_name, with_separators};
use crate::history;
use crate::notes::RecordNotes;
use crate::schema::type_name;
use crate::task::{FILE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{CONTROL, Look, button, caption, icon_button, menu, nav, no_data, picker, problem};

mod remote;
mod save;

use save::{Saved, Start, delete, is_edited, replace_with, save};

/// What a person wants to do with the open record.
enum Ask {
    Edit,
    Delete,
}

/// The width of the names of the fields.
const NAMES: f32 = 92.0;

/// The record in the panel, and the changes that are not saved.
pub struct RecordPanel {
    pub collection: String,
    /// `None` is a new record.
    pub id: Option<u64>,
    /// The citation that led here.
    cited: Option<Cited>,
    /// The records that led here through links.
    trail: Vec<(String, u64)>,
    /// One text for each field while the user edits.
    draft: Option<Vec<String>>,
    /// The record as the form knows it. A new record has nothing here.
    start: Start,
    /// The schema that the panel or its form knows. It has the number of the collection.
    seen: Option<Catalog>,
    /// The positions of the fields that somebody else changed before the last save, which was refused.
    /// The form marks them.
    changed: Vec<usize>,
    /// The new files of the draft by the position of the field. `None` removes the file.
    files: HashMap<usize, Option<File>>,
    /// The file that the user wants to save on the disk.
    wanted: Option<(String, File)>,
    /// The file on its way to the disk.
    saving: Option<Task<Result<String, String>>>,
    /// A change on its way to another computer.
    sending: Option<remote::Sending>,
    /// Nobody knows if the last change was saved.
    is_unknown: bool,
    /// The values that the user saw at the click on "Delete", until the answer.
    asks_delete: Option<Vec<Value<'static>>>,
    /// Shows very long texts complete.
    has_long_texts: bool,
    error: Option<String>,
    /// The person tried something that these changes stop.
    is_warned: bool,
    /// The notes of agents about this record.
    pub notes: RecordNotes,
    /// The change that could not be taken back, and why.
    undo_error: Option<(u64, String)>,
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
            cited: None,
            trail: Vec::new(),
            draft: None,
            start: Start::new(),
            seen: None,
            changed: Vec::new(),
            files: HashMap::new(),
            wanted: None,
            saving: None,
            sending: None,
            is_unknown: false,
            asks_delete: None,
            has_long_texts: false,
            error: None,
            is_warned: false,
            notes: RecordNotes::default(),
            undo_error: None,
        }
    }

    /// Shows the record of a citation.
    pub fn cited(citation: Citation) -> Self {
        let panel = Self::new(citation.collection.clone(), citation.id);
        Self { cited: Some(Cited::new(citation)), ..panel }
    }

    /// Goes to the record of a citation, like [`Self::follow`].
    pub fn follow_citation(&mut self, citation: Citation) {
        self.follow(citation.collection.clone(), citation.id);
        self.cited = Some(Cited::new(citation));
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.saving.is_none()
            && self.sending.is_none()
            && self.cited.as_ref().is_none_or(Cited::is_ready)
    }

    /// Starts a new record. Its fields have their default values.
    pub fn add(collection: &Collection, snapshot: &Snapshot) -> Self {
        let zone = grid::zone(snapshot);
        let mut panel = Self::new(collection.name.clone(), 0);
        panel.seen = Some(snapshot.catalog().clone());
        panel.id = None;
        panel.draft = Some(collection.fields.iter().map(|f| default_text(f, zone)).collect());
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

    /// Uses the new name of a collection on the way back. The panel finds its own one by itself.
    pub fn rename(&mut self, old: &str, now: &str) {
        for (name, _) in self.trail.iter_mut().filter(|(name, _)| name == old) {
            now.clone_into(name);
        }
    }

    /// Returns `true` while there are changes that are not saved.
    pub fn is_editing(&self) -> bool {
        self.draft.is_some() || self.sending.is_some()
    }

    /// Starts an edit with the values that the user sees.
    fn edit(&mut self, values: &[Value<'_>], snapshot: &Snapshot) {
        let zone = grid::zone(snapshot);
        self.seen = Some(snapshot.catalog().clone());
        let field = |value: &Value<'_>| (grid::text(value, zone), value.clone().into_owned());
        self.start = values.iter().map(field).collect();
        self.draft = Some(self.start.iter().map(|(text, _)| text.clone()).collect());
        self.changed.clear();
        self.files.clear();
        self.is_warned = false;
        self.error = None;
    }

    /// Keeps the panel at its collection when that one gets another name.
    fn follow_new_name(&mut self, snapshot: &Snapshot) {
        let seen = self.seen.get_or_insert_with(|| snapshot.catalog().clone());
        if let Some(now) = snapshot.catalog().same_collection(seen, &self.collection)
            && now.name != self.collection
        {
            self.collection.clone_from(&now.name);
            seen.clone_from(snapshot.catalog());
        }
    }

    /// Adds the fields to the form that the collection got after the form was opened. In a saved record
    /// they start with their values of now, so the next save does not replace these.
    fn take_new_fields(&mut self, snapshot: &Snapshot, schema: &Collection) {
        let Some(draft) = &mut self.draft else { return };
        if draft.len() >= schema.fields.len() {
            return;
        }
        let zone = grid::zone(snapshot);
        let record = self.id.and_then(|id| snapshot.get(&self.collection, id).ok().flatten());
        for field in &schema.fields[draft.len()..] {
            if self.id.is_none() {
                draft.push(default_text(field, zone));
                continue;
            }
            let value = record.as_ref().and_then(|record| record.value(&field.name).ok());
            let value = value.unwrap_or(Value::Null).into_owned();
            let text = grid::text(&value, zone);
            draft.push(text.clone());
            self.start.push((text, value));
        }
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
        // A file can have the same text and another content, so this compares the values.
        let is_new = |f: &usize| self.start.get(*f).map(|(_, old)| old) != Some(&now[*f].1);
        self.changed = (0..now.len()).filter(is_new).collect();
        self.start = now;
    }

    /// Tells the user why another record does not open.
    pub fn warn_unsaved(&mut self) {
        self.is_warned = true;
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> PanelAnswer {
        let mut answer = PanelAnswer::default();
        if db.file().is_some() {
            self.follow_new_name(snapshot);
        }
        self.take_answer(ui, snapshot, &mut answer);
        let Ok(schema) = snapshot.catalog().collection(&self.collection) else {
            answer.close = true;
            return answer;
        };
        let ask = self.show_head(ui, snapshot, &mut answer);
        ui.add_space(6.0);
        self.is_warned &= self.is_editing();
        if self.is_warned {
            // A long form can hide its end, so this stays over it.
            problem(ui, if self.sending.is_some() { WAIT } else { UNSAVED });
            ui.add_space(6.0);
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.draft.is_some() {
                self.take_new_fields(snapshot, schema);
                self.show_form(ui, db, snapshot, schema, &mut answer);
            } else if let Some(id) = self.id {
                match snapshot.get(&self.collection, id) {
                    Ok(Some(record)) => {
                        let values: Vec<Value<'_>> = schema
                            .fields
                            .iter()
                            .map(|f| record.value(&f.name).unwrap_or(Value::Null))
                            .collect();
                        match ask {
                            Some(Ask::Edit) => self.edit(&values, snapshot),
                            Some(Ask::Delete) => {
                                let seen = values.iter().cloned().map(Value::into_owned);
                                self.asks_delete = Some(seen.collect());
                            }
                            None => {}
                        }
                        match db {
                            Database::File(file) => {
                                self.show_delete(ui, file, snapshot, id, &mut answer);
                            }
                            Database::Cloud(cloud) => {
                                self.show_remote_delete(ui, cloud, snapshot.catalog(), id);
                            }
                        }
                        if let Some(cited) = &mut self.cited {
                            cited.show(ui, db, snapshot, &self.collection);
                        }
                        self.show_fields(ui, snapshot, schema, &values, &mut answer);
                        self.save_file(ui, db, id, &mut answer);
                        self.show_inbound(ui, snapshot, id, &mut answer);
                        if snapshot.file().is_some() {
                            let name = record_name(snapshot, &self.collection, id as i64);
                            let record = (self.collection.as_str(), id, name);
                            self.notes.show(ui, snapshot, record, &mut answer.actions);
                        }
                    }
                    Ok(None) => {
                        ui.label("This record does not exist anymore.");
                    }
                    Err(error) => no_data(ui, &error),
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

    /// The place of the record, and what a person can do with it.
    fn show_head(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        answer: &mut PanelAnswer,
    ) -> Option<Ask> {
        let p = palette(ui);
        let mut ask = None;
        ui.horizontal(|ui| {
            if let Some((collection, id)) = self.trail.last().cloned() {
                let name = record_name(snapshot, &collection, id as i64);
                if icon_button(ui, icon::ARROW_LEFT, &format!("Back to {name}")).clicked() {
                    self.trail.pop();
                    let mut back = Self::new(collection, id);
                    back.trail = std::mem::take(&mut self.trail);
                    *self = back;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // An answer that is on its way needs its place.
                answer.close |=
                    icon_button(ui, icon::X, "Close").clicked() && self.sending.is_none();
                let can_write = snapshot.can_write(&self.collection);
                if self.id.is_some() && !self.is_editing() && can_write {
                    let more = icon_button(ui, icon::DOTS_THREE, "More for this record");
                    ask = menu(&more, |ui| {
                        nav(ui, icon::TRASH, "Delete", "", false).then_some(Ask::Delete)
                    });
                    if icon_button(ui, icon::PENCIL_SIMPLE, "Edit").clicked() {
                        ask = Some(Ask::Edit);
                    }
                }
                let place = match self.id {
                    Some(id) => format!("Record {id} in {}", self.collection),
                    None => format!("New record in {}", self.collection),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(note(place, p).size(13.5)).truncate());
                });
            });
        });
        if let Some(id) = self.id {
            ui.add_space(12.0);
            ui.label(title(record_name(snapshot, &self.collection, id as i64), 22.0));
        }
        ask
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
            let is_cited = self.cited.as_ref().is_some_and(|cited| cited.has(name));
            let (label, ink) = match is_cited {
                true => (format!("{name}, cited"), p.live),
                false => (name.to_owned(), p.muted),
            };
            ui.add_space(3.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(NAMES, 0.0), |ui| {
                    ui.set_width(NAMES);
                    ui.add(Label::new(RichText::new(label).color(ink)).wrap());
                });
                ui.vertical(|ui| self.show_value(ui, snapshot, (name, ty), value, answer));
            });
        }
    }

    fn show_value(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        (name, ty): (&str, &Type),
        value: &Value<'_>,
        answer: &mut PanelAnswer,
    ) {
        let p = palette(ui);
        // A line of text next to its name, and not a control.
        ui.spacing_mut().interact_size.y = 0.0;
        match (ty, value) {
            (_, Value::Null) => {
                ui.colored_label(p.muted, "Empty");
            }
            (_, Value::File(file)) => {
                ui.horizontal(|ui| {
                    let text = format!("Save a copy of {name}");
                    if icon_button(ui, icon::DOWNLOAD_SIMPLE, &text).clicked() {
                        self.wanted = Some((name.to_owned(), (**file).clone()));
                    }
                    ui.add(Label::new(file.to_string()).truncate());
                });
            }
            (Type::Link(_), _) => {
                let place = ui.cursor().min;
                answer.actions.extend(grid::cell(ui, snapshot, value, ty));
                // Without the other links of a table around it, a link needs its line.
                let link = Rect::from_min_max(place, ui.min_rect().max);
                let line = Stroke::new(1.0, p.muted.gamma_multiply(0.6));
                ui.painter().hline(link.x_range(), link.bottom() + 1.0, line);
            }
            (_, Value::Choice(place, choice)) => {
                ui.horizontal(|ui| {
                    grid::dot(ui, *place);
                    ui.label(choice.as_ref());
                });
            }
            (Type::Money(currency), _) => {
                ui.label(format!("{} {currency}", with_separators(&value.show(ty))));
            }
            (_, Value::Str(text) | Value::Json(text)) if !self.has_long_texts => {
                let start = grid::start_of(text, grid::LONG);
                // Before the text, because its end is far away. The form for an edit has all of it too.
                if matches!(start, Cow::Owned(_))
                    && button(ui, "", "Show the complete text", Look::Quiet).clicked()
                {
                    self.has_long_texts = true;
                }
                ui.label(start.into_owned());
            }
            _ => {
                ui.label(grid::text(value, grid::zone(snapshot)));
            }
        }
    }

    /// Asks for a place on the disk and writes the wanted file. The app never opens a file, because
    /// it can come from anyone.
    fn save_file(&mut self, ui: &Ui, db: &Database, id: u64, answer: &mut PanelAnswer) {
        match finished(&mut self.saving) {
            Some(Ok(message)) => {
                self.error = None;
                answer.actions.push(Action::Saved(message));
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let Some((field, file)) = self.wanted.take() else { return };
        // The name can come from another computer, and it has no folder.
        let Some(path) = rfd::FileDialog::new().set_file_name(file.name()).save_file() else {
            return;
        };
        let (db, collection) = (db.clone(), self.collection.clone());
        let task = Task::start(ui.ctx(), move || {
            let read = || db.read()?.content((&collection, id, &field), &file);
            let bytes = read().map_err(|error| error.to_string());
            let saved = bytes.and_then(|b| replace_with(&path, &b).map_err(|e| e.to_string()));
            saved.map_err(|error| format!("Cannot save {}: {error}", file.name()))?;
            Ok(format!("Saved {file} on the disk"))
        });
        self.saving = Some(task.on_fault(FILE_FAULT));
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
                    ui.add_space(16.0);
                    caption(ui, "Linked from");
                }
                let area = vec2(ui.available_width(), CONTROL);
                let area = Rect::from_min_size(ui.cursor().min, area);
                ui.painter().rect_filled(area, 7.0, palette(ui).quiet);
                if nav(ui, "", &collection.name, &format!("{}  ›", with_separators(&count)), false)
                {
                    let collection = collection.name.clone();
                    answer.actions.push(Action::Browse { collection, filter });
                }
            }
        }
    }

    /// Asks before a delete.
    fn show_delete(
        &mut self,
        ui: &mut Ui,
        db: &honk_core::Database,
        snapshot: &Snapshot,
        id: u64,
        answer: &mut PanelAnswer,
    ) {
        let Some(seen) = self.asks_delete.take() else { return };
        let has_history = snapshot.catalog().history.is_some();
        ui.label(if has_history {
            "Delete this record? You can take it back in the history."
        } else {
            "Delete this record for good?"
        });
        ui.horizontal_wrapped(|ui| {
            let is_delete = button(ui, "", "Delete record", Look::Danger).clicked();
            let hint =
                format!("Also removes its history. No one can take this back. {AFTER_PURGE}");
            let is_purge = has_history
                && button(ui, "", "Delete for ever", Look::Ghost).on_hover_text(hint).clicked();
            let is_kept = button(ui, "", "Keep it", Look::Quiet).clicked();
            if is_delete || is_purge {
                match delete(db, snapshot.catalog(), &self.collection, id, &seen, is_purge) {
                    Ok(true) => {
                        answer.close = true;
                        let message = format!("Deleted record {id} from {}", self.collection);
                        answer.actions.push(match is_purge {
                            true => Action::Purged(format!("{message}. {AFTER_PURGE}")),
                            false => Action::Changed(message),
                        });
                    }
                    Ok(false) => self.error = Some(NOT_DELETED.into()),
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            if !(is_delete || is_purge || is_kept) {
                self.asks_delete = Some(seen);
            }
        });
        ui.add_space(10.0);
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
            if self.changed.contains(&f)
                && let Some((now, _)) = self.start.get(f)
            {
                let mark = if !is_edited(f, text, &self.start, &self.files) {
                    NEW_VALUE.to_owned()
                } else if now.is_empty() {
                    "Saved now: nothing".to_owned()
                } else {
                    format!("Saved now: {now}")
                };
                ui.colored_label(p.muted, mark);
            }
            if field.auto.is_some() {
                let number = if text.is_empty() { "Gets the next number" } else { text.as_str() };
                ui.label(number).labelled_by(label.id);
                continue;
            }
            if field.ty == Type::File && db.file().is_none() {
                remote::show_file(ui, text);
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
        let file = match db {
            Database::File(file) => file,
            Database::Cloud(cloud) => return self.show_remote_buttons(ui, cloud, schema, answer),
        };
        let draft = draft.clone();
        ui.horizontal(|ui| {
            let text = if self.id.is_some() { "Save changes" } else { "Save record" };
            if button(ui, "", text, Look::Main).clicked() {
                let seen = self.seen.as_ref().unwrap_or(snapshot.catalog());
                match save(file, seen, schema, self.id, &draft, &self.start, &self.files) {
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
                    Ok(Saved::Refused(why) | Saved::Unknown(why)) => self.error = Some(why),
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

/// The text of a field in the form of a new record.
fn default_text(field: &Field, zone: Zone) -> String {
    match field.default_now(zone) {
        Ok(Value::Null) | Err(_) => String::new(),
        Ok(value) => grid::text(&value, zone),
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
    let chooser = picker(("choice", name)).width(ui.available_width());
    let options = |ui: &mut Ui| {
        ui.selectable_value(text, String::new(), "Empty");
        for choice in choices.names() {
            ui.selectable_value(text, choice.to_owned(), choice);
        }
    };
    chooser.selected_text(shown).show_ui(ui, options).response
}

/// What a person reads when the changes in the form stop something else.
pub const UNSAVED: &str = "Save or discard these changes first.";
const WAIT: &str = "Wait for the answer.";
const CHANGED: &str = "Nothing was saved: this record changed while you edited it. The form marks \
    each field that changed. Save again to replace it with your edits, or discard them.";
const NEW_VALUE: &str = "Changed while you edited. This is the new value.";
const GONE: &str = "Nothing was saved: this record was deleted while you edited it.";
const NOT_DELETED: &str = "Nothing was deleted: this record changed after you selected Delete. Look at \
    the new values first.";
