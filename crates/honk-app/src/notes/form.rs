//! The dialog that adds, corrects and deletes a note.
//!
//! A corrected note becomes a note of the owner, and agents trust it more. So the dialog shows every part
//! that it saves, and it saves nothing that a person cannot see.

use eframe::egui::{Key, Label, Margin, RichText, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use honk_core::{Database, Error, ErrorCode, NewNote, Note, Recall, RecordRef, Value};

use super::{ALSO, About, SOURCE, TIMEOUT, readers, vector_of};
use crate::app::Action;
use crate::cited::{plain_line, remove_hidden};
use crate::data::Snapshot;
use crate::grid::{self, name_in, record_name};
use crate::history::BY;
use crate::schema::Answer;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, picker, problem};

/// The limits of the engine.
const TOPIC: usize = 120;
const TEXT: usize = 4_000;
const OTHER_WORDS: usize = 1_000;
const FROM: usize = 400;

/// A note or a record that the old note names. The person can leave it out.
struct Named {
    to: To,
    name: String,
    is_kept: bool,
}

enum To {
    Note(u64),
    Record(RecordRef),
}

/// The dialog for one note.
pub struct NoteForm {
    about: About,
    /// The note that this one replaces.
    old: Option<Box<Note>>,
    topic: String,
    text: String,
    also: String,
    source: String,
    named: Vec<Named>,
    is_pinned: bool,
    /// The dialog took signs out that nobody can see.
    is_cleaned: bool,
    asks_delete: bool,
    /// The model needs a moment for a long text, so the window does not wait for it.
    saving: Option<Task<Result<(), String>>>,
    error: Option<String>,
}

impl NoteForm {
    pub fn new(about: About) -> Self {
        Self {
            about,
            old: None,
            topic: String::new(),
            text: String::new(),
            also: String::new(),
            source: String::new(),
            named: Vec::new(),
            is_cleaned: false,
            is_pinned: false,
            asks_delete: false,
            saving: None,
            error: None,
        }
    }

    pub fn correct(old: &Note, snapshot: &Snapshot) -> Self {
        let of = old.about.as_deref().zip(old.record);
        let record = of.map(|(of, id)| (id, record_name(snapshot, of, id as i64)));
        let mut form = Self {
            topic: old.topic.clone(),
            text: old.text.clone(),
            also: old.also.clone().unwrap_or_default(),
            source: old.source.clone().unwrap_or_default(),
            named: named(old, snapshot),
            is_pinned: old.pinned,
            old: Some(Box::new(old.clone())),
            ..Self::new(About { collection: old.about.clone(), record })
        };
        form.clean();
        form
    }

    /// The role of the database that wrote the old note. Its notes stay its own, so the owner writes
    /// another one.
    fn role(&self) -> Option<&str> {
        let role = self.old.as_ref()?.role.as_str();
        (!matches!(role, "admin" | "write")).then_some(role)
    }

    /// Takes out what nobody can see, so that the person saves only what the dialog shows.
    fn clean(&mut self) {
        for text in [&mut self.topic, &mut self.text, &mut self.also, &mut self.source] {
            self.is_cleaned |= remove_hidden(text);
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.saving.is_none()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, snapshot: &Snapshot) -> Answer {
        let mut answer = Answer::Open;
        match finished(&mut self.saving) {
            Some(Ok(())) => {
                let message = format!("Saved the note {}", plain_line(self.topic.trim()));
                return Answer::Created(vec![Action::Changed(message)]);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let is_saving = self.saving.is_some();
        dialog(ui.ctx(), "note").show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            let name = match (&self.old, self.role()) {
                (None, _) => "New note",
                (Some(_), None) => "Correct a note",
                (Some(_), Some(_)) => "Write your own version",
            };
            ui.label(title(name, 20.0));
            ui.add_space(4.0);
            let most = (ui.ctx().content_rect().height() - 220.0).max(120.0);
            ScrollArea::vertical().id_salt("parts").max_height(most).show(ui, |ui| {
                ui.add_enabled_ui(!is_saving, |ui| self.show_fields(ui, snapshot));
            });
            self.clean();
            if self.is_cleaned {
                ui.add_space(6.0);
                let text = "The text had signs that nobody can see. They are taken out.";
                ui.add(Label::new(RichText::new(text)).wrap());
            }
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if is_saving {
                    ui.spinner();
                    ui.label("Saving the note");
                    return;
                }
                if self.asks_delete {
                    self.ask_delete(ui, db, snapshot, &mut answer);
                    return;
                }
                let can_save = !self.topic.trim().is_empty() && !self.text.trim().is_empty();
                let save = ui.add_enabled_ui(can_save, |ui| {
                    button(ui, icon::CHECK, "Save the note", Look::Main)
                });
                if save.inner.on_disabled_hover_text("A note needs a name and a text").clicked() {
                    self.save(ui, db);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
                if self.old.is_some() && button(ui, icon::TRASH, "Delete", Look::Ghost).clicked() {
                    self.asks_delete = true;
                }
            });
        });
        let is_escape = ui.input(|i| i.key_pressed(Key::Escape));
        if is_escape && !is_saving && matches!(answer, Answer::Open) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn show_fields(&mut self, ui: &mut Ui, snapshot: &Snapshot) {
        let p = palette(ui);
        if self.old.is_some() || self.about.record.is_some() {
            ui.label(note(format!("About {}", self.about.text()), p));
        } else {
            ui.horizontal(|ui| {
                let label = ui.label("About");
                let shown = self.about.collection.clone();
                let shown = shown.unwrap_or_else(|| "The whole database".into());
                let chooser = picker("note about").width(260.0).selected_text(shown);
                let chooser = chooser.show_ui(ui, |ui| {
                    let about = &mut self.about.collection;
                    ui.selectable_value(about, None, "The whole database");
                    let all = snapshot.catalog().collections.iter();
                    for of in all.filter(|of| !of.memory) {
                        ui.selectable_value(about, Some(of.name.clone()), &of.name);
                    }
                });
                chooser.response.labelled_by(label.id);
            });
        }
        ui.add_space(8.0);
        if self.old.is_some() && self.role().is_none() {
            // Another name is another note.
            ui.add(Label::new(title(plain_line(&self.topic), 16.0)).wrap());
        } else {
            let label = ui.label("Name");
            let name = TextEdit::singleline(&mut self.topic)
                .hint_text("Short, for example: refund rule")
                .char_limit(TOPIC)
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY);
            ui.add(name).labelled_by(label.id);
        }
        ui.add_space(6.0);
        long_text(
            ui,
            "Note",
            "One fact, clear for somebody who knows nothing else",
            TEXT,
            &mut self.text,
        );
        ui.add_space(6.0);
        if let Some(old) = &self.old {
            if old.also.is_some() {
                long_text(ui, ALSO, "", OTHER_WORDS, &mut self.also);
                ui.add_space(6.0);
            }
            if old.source.is_some() {
                long_text(ui, SOURCE, "", FROM, &mut self.source);
                ui.add_space(6.0);
            }
            for named in &mut self.named {
                ui.checkbox(&mut named.is_kept, &named.name);
            }
            if let Some(space) = &old.space {
                ui.add(Label::new(note(format!("Space: {}", plain_line(space)), p)).wrap());
            }
            if let Some(until) = old.until {
                let until = grid::text(&Value::Timestamp(until), grid::zone(snapshot));
                ui.label(note(format!("Nobody gets it after {until}"), p));
            }
        }
        ui.checkbox(&mut self.is_pinned, "Pinned: agents get it first");
        ui.add_space(8.0);
        ui.label(note("Who can read it", p));
        ui.add(Label::new(readers("admin", self.about.record.is_some())).wrap());
        let who = match (self.role(), &self.old) {
            (Some(role), _) => format!(
                "This becomes a new note of yours. The role {role} keeps its note until you delete it, so an agent can get both."
            ),
            (None, Some(old)) if old.role != "admin" => {
                "After you save it, the note is yours, and an agent cannot change it.".into()
            }
            _ => "Only the owner of the database can change or delete it.".into(),
        };
        ui.add(Label::new(note(who, p)).wrap());
    }

    /// Every part is on the dialog.
    fn new_note(&self) -> NewNote {
        let optional = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let kept = || self.named.iter().filter(|named| named.is_kept);
        let old = self.old.as_ref();
        NewNote {
            topic: self.topic.trim().into(),
            text: self.text.trim().into(),
            also: optional(&self.also),
            source: optional(&self.source),
            about: self.about.collection.clone(),
            record: self.about.record.as_ref().map(|(id, _)| *id),
            links: kept()
                .filter_map(|it| if let To::Note(id) = it.to { Some(id) } else { None })
                .collect(),
            cites: kept()
                .filter_map(|it| if let To::Record(to) = &it.to { Some(to.clone()) } else { None })
                .collect(),
            space: old.and_then(|old| old.space.clone()),
            until: old.and_then(|old| old.until),
            pinned: Some(self.is_pinned),
            replaces: old.filter(|_| self.role().is_none()).map(|old| old.version),
            vector: None,
        }
    }

    fn save(&mut self, ui: &Ui, db: &Database) {
        self.error = None;
        let (mut new, db) = (self.new_note(), db.clone());
        let task = Task::start(ui.ctx(), move || {
            // The other writers do not wait for the model. The engine refuses a wrong text.
            if new.check_texts().is_ok() {
                new.vector = vector_of(&new.text_for_vector());
            }
            let saved = db.change(move |writer| {
                writer.sign(BY, None);
                writer.remember(&new, true).map(|_| ())
            });
            saved.map_err(|error| explain(&error))
        });
        self.saving = Some(task.on_fault(CHANGE_FAULT));
    }

    fn ask_delete(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot, answer: &mut Answer) {
        let has_history = snapshot.catalog().history.is_some();
        ui.label(if has_history {
            "Delete it? You can take it back in the history."
        } else {
            "Delete it for good?"
        });
        let is_delete = button(ui, "", "Delete the note", Look::Danger).clicked();
        if button(ui, "", "Keep it", Look::Quiet).clicked() {
            self.asks_delete = false;
        }
        let Some(old) = self.old.as_ref().filter(|_| is_delete) else { return };
        let (id, version) = (old.id, old.version);
        let deleted = db.change(move |writer| {
            writer.sign(BY, None);
            writer.forget(id, Some(version), true)
        });
        match deleted {
            Ok(()) => {
                let message = format!("Deleted the note {}", plain_line(&old.topic));
                *answer = Answer::Created(vec![Action::Changed(message)]);
            }
            Err(error) => {
                self.asks_delete = false;
                self.error = Some(explain(&error));
            }
        }
    }
}

/// The messages of the engine are for programs, which send a version.
fn explain(error: &Error) -> String {
    match error {
        Error::Input(error) if error.code == ErrorCode::NoteExists => {
            "There is a note with this name already. Open it to correct it, or use another name."
                .into()
        }
        Error::Input(error) if error.code == ErrorCode::RecordChanged => {
            "Somebody changed this note in the meantime. Close this window and open the note again."
                .into()
        }
        other => other.to_string(),
    }
}

/// A text of more lines. A long one scrolls, so that the parts under it stay in sight.
fn long_text(ui: &mut Ui, name: &str, hint: &str, limit: usize, text: &mut String) {
    let label = ui.label(name);
    ScrollArea::vertical().id_salt(name).max_height(180.0).show(ui, |ui| {
        let input = TextEdit::multiline(text)
            .hint_text(hint)
            .char_limit(limit)
            .margin(Margin::symmetric(10, 7))
            .desired_rows(if limit == TEXT { 5 } else { 1 })
            .desired_width(f32::INFINITY);
        ui.add(input).labelled_by(label.id);
    });
}

/// The notes and the records that a note names, with their names.
fn named(old: &Note, snapshot: &Snapshot) -> Vec<Named> {
    let wanted = Recall {
        ids: old.links.clone(),
        from_others: true,
        limit: Some(old.links.len()),
        timeout: Some(TIMEOUT),
        ..Recall::default()
    };
    let found = if old.links.is_empty() {
        None
    } else {
        snapshot.file().and_then(|file| file.recall(&wanted).ok())
    };
    let notes = old.links.iter().map(|id| {
        let mut found = found.iter().flat_map(|found| &found.notes);
        let topic = found.find(|note| note.id == *id).map(|note| plain_line(&note.topic));
        let name = format!("Linked to the note: {}", topic.unwrap_or_else(|| id.to_string()));
        Named { to: To::Note(*id), name, is_kept: true }
    });
    let records = old.cites.iter().map(|to| {
        let name = plain_line(&record_name(snapshot, &to.collection, to.id as i64));
        let name = format!("Cites the record: {}", name_in(&name, &to.collection, to.id));
        Named { to: To::Record(to.clone()), name, is_kept: true }
    });
    notes.chain(records).collect()
}
