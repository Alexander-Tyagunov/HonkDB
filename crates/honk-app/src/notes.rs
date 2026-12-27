//! The notes about one record on its panel, and the dialog that adds, corrects and deletes a note.

use std::time::Duration;

use eframe::egui::{Align, Frame, Key, Label, Layout, Margin, RichText, TextEdit, Ui};
use egui_phosphor::regular as icon;
use honk_core::{Database, Error, ErrorCode, NewNote, Note, Recall, Snapshot};

use crate::app::Action;
use crate::cited::with_codes;
use crate::grid::{one_line, start_of};
use crate::history::BY;
use crate::schema::Answer;
use crate::theme::{medium, note, palette, title};
use crate::ui::{Look, button, caption, dialog, icon_button, picker, problem};

/// The limits of the engine.
const TOPIC: usize = 120;
const TEXT: usize = 4_000;
/// The most characters of a note on the panel of a record.
const SHORT: usize = 400;
/// The most notes on the panel of a record.
const MOST: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(1);

/// What a note is about: a record, a collection, or the complete database.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub collection: Option<String>,
    /// The id and the name of the record.
    pub record: Option<(u64, String)>,
}

impl About {
    pub fn text(&self) -> String {
        match (&self.collection, &self.record) {
            (Some(of), Some((_, name))) => format!("{} in {of}", one_line(name)),
            (Some(of), None) => format!("the collection {of}"),
            (None, _) => "the whole database".into(),
        }
    }
}

/// Who can read a note, by the rights that the engine enforces today.
pub fn readers(role: &str, is_about_record: bool) -> String {
    let record =
        if is_about_record { " Who cannot read the record does not see the note." } else { "" };
    match role {
        "admin" | "write" => format!(
            "Every person and program that can read this database, and each role that can read notes.{record}"
        ),
        role => format!("The role {role}, and people and programs without a role.{record}"),
    }
}

/// The dialog for one note.
pub struct NoteForm {
    about: About,
    /// The note that this one replaces.
    old: Option<Box<Note>>,
    topic: String,
    text: String,
    is_pinned: bool,
    asks_delete: bool,
    error: Option<String>,
}

impl NoteForm {
    pub fn new(about: About) -> Self {
        Self {
            about,
            old: None,
            topic: String::new(),
            text: String::new(),
            is_pinned: false,
            asks_delete: false,
            error: None,
        }
    }

    /// `name` is the name of the record that the note is about.
    pub fn correct(old: &Note, name: Option<String>) -> Self {
        let about = About { collection: old.about.clone(), record: old.record.zip(name) };
        Self {
            topic: old.topic.clone(),
            text: old.text.clone(),
            is_pinned: old.pinned,
            old: Some(Box::new(old.clone())),
            ..Self::new(about)
        }
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, snapshot: &Snapshot) -> Answer {
        let mut answer = Answer::Open;
        dialog(ui.ctx(), "note").show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            let name = if self.old.is_some() { "Correct a note" } else { "New note" };
            ui.label(title(name, 20.0));
            ui.add_space(4.0);
            self.show_fields(ui, snapshot);
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if self.asks_delete {
                    self.ask_delete(ui, db, snapshot, &mut answer);
                    return;
                }
                let can_save = !self.topic.trim().is_empty() && !self.text.trim().is_empty();
                let save = ui.add_enabled_ui(can_save, |ui| {
                    button(ui, icon::CHECK, "Save the note", Look::Main)
                });
                if save.inner.on_disabled_hover_text("A note needs a name and a text").clicked() {
                    self.save(db, &mut answer);
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
                if self.old.is_some() && button(ui, icon::TRASH, "Delete", Look::Ghost).clicked() {
                    self.asks_delete = true;
                }
            });
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) && matches!(answer, Answer::Open) {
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
        if self.old.is_some() {
            // Another name is another note.
            ui.add(Label::new(title(one_line(&self.topic), 16.0)).wrap());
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
        let label = ui.label("Note");
        let text = TextEdit::multiline(&mut self.text)
            .hint_text("One fact, clear for somebody who knows nothing else")
            .char_limit(TEXT)
            .margin(Margin::symmetric(10, 7))
            .desired_rows(5)
            .desired_width(f32::INFINITY);
        ui.add(text).labelled_by(label.id);
        ui.add_space(6.0);
        ui.checkbox(&mut self.is_pinned, "Pinned: agents get it first");
        ui.add_space(8.0);
        ui.label(note("Who can read it", p));
        ui.add(Label::new(readers("admin", self.about.record.is_some())).wrap());
        let is_of_agent = self.old.as_ref().is_some_and(|old| old.role != "admin");
        let who = if is_of_agent {
            "After you save it, the note is yours, and an agent cannot change it."
        } else {
            "Only the owner of the database can change or delete it."
        };
        ui.add(Label::new(note(who, p)).wrap());
    }

    /// The new version keeps all parts of the old one that the dialog does not show.
    fn new_note(&self) -> NewNote {
        let new = NewNote {
            topic: self.topic.trim().into(),
            text: self.text.trim().into(),
            about: self.about.collection.clone(),
            record: self.about.record.as_ref().map(|(id, _)| *id),
            pinned: Some(self.is_pinned),
            ..NewNote::default()
        };
        let Some(old) = &self.old else { return new };
        NewNote {
            also: old.also.clone(),
            space: old.space.clone(),
            source: old.source.clone(),
            until: old.until,
            links: old.links.clone(),
            cites: old.cites.clone(),
            record: old.record,
            replaces: Some(old.version),
            // The vector had the meaning of the old text.
            ..new
        }
    }

    fn save(&mut self, db: &Database, answer: &mut Answer) {
        let new = self.new_note();
        let saved = db.change(move |writer| {
            writer.sign(BY, None);
            writer.remember(&new, true)
        });
        match saved {
            Ok(_) => {
                let message = format!("Saved the note {}", one_line(self.topic.trim()));
                *answer = Answer::Created(vec![Action::Changed(message)]);
            }
            Err(error) => self.error = Some(explain(&error)),
        }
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
                let message = format!("Deleted the note {}", one_line(&old.topic));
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

/// Notes about one record.
struct Own {
    notes: Vec<Note>,
    /// The number of others.
    more: usize,
}

/// The notes about the record of a panel.
#[derive(Default)]
pub struct RecordNotes {
    read: Option<(String, u64, Result<Own, String>)>,
    /// The panel goes to the notes in the next frame.
    pub is_wanted: bool,
}

impl RecordNotes {
    /// Reads the notes again after a change.
    pub fn reload(&mut self) {
        self.read = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        (collection, id, name): (&str, u64, String),
        actions: &mut Vec<Action>,
    ) {
        // A note cannot be about another note.
        if snapshot.catalog().collection(collection).is_ok_and(|of| of.memory) {
            return;
        }
        let is_same = |(of, record, _): &(String, u64, _)| of == collection && *record == id;
        let is_fresh = self.read.as_ref().is_some_and(is_same);
        if !is_fresh {
            let wanted = Recall {
                about: Some(collection.into()),
                record: Some(id),
                from_others: true,
                limit: Some(MOST),
                timeout: Some(TIMEOUT),
                ..Recall::default()
            };
            // The recall also gives the notes of the records around this one, the nearest ones first.
            let own =
                |note: &Note| note.record == Some(id) && note.about.as_deref() == Some(collection);
            let found = snapshot.recall(&wanted).and_then(|found| {
                let notes: Vec<Note> = found.notes.into_iter().filter(own).collect();
                let count = snapshot.count_notes(collection, &[id], true, Some(TIMEOUT))?;
                let count = count.first().map_or(0, |count| *count as usize);
                Ok(Own { more: count.saturating_sub(notes.len()), notes })
            });
            let found = found.map_err(|error| error.to_string());
            self.read = Some((collection.into(), id, found));
        }
        let Some((.., found)) = &self.read else { return };
        ui.add_space(16.0);
        let head = ui.horizontal(|ui| caption(ui, "What agents know"));
        if std::mem::take(&mut self.is_wanted) {
            head.response.scroll_to_me(Some(Align::TOP));
        }
        match found {
            Err(error) => problem(ui, error),
            Ok(found) if found.notes.is_empty() => {
                ui.label(note("There is no note about this record.", palette(ui)));
            }
            Ok(found) => {
                for it in &found.notes {
                    show_short(ui, it, &name, actions);
                }
                if found.more > 0 {
                    let more = format!("{} more in the graph", found.more);
                    ui.label(note(more, palette(ui)));
                }
            }
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if button(ui, icon::PLUS, "Add a note", Look::Quiet).clicked() {
                let about = About { collection: Some(collection.into()), record: Some((id, name)) };
                actions.push(Action::WriteNote(Box::new(NoteForm::new(about))));
            }
            let has_notes = found.as_ref().is_ok_and(|found| !found.notes.is_empty());
            if has_notes && button(ui, icon::GRAPH, "Show in the graph", Look::Ghost).clicked() {
                actions.push(Action::ShowKnowledge(Spot::Record(collection.into(), id)));
            }
        });
    }
}

/// A place in the graph of the knowledge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    Collection(String),
    Record(String, u64),
}

/// A note on the panel of its record. Its text comes from its writer, so it is only shown.
fn show_short(ui: &mut Ui, it: &Note, name: &str, actions: &mut Vec<Action>) {
    let p = palette(ui);
    let frame = Frame::new().fill(p.quiet).corner_radius(8).inner_margin(Margin::symmetric(10, 8));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = format!("Correct {}", one_line(&start_of(&it.topic, 60)));
                if icon_button(ui, icon::PENCIL_SIMPLE, &hint).clicked() {
                    let form = NoteForm::correct(it, Some(name.to_owned()));
                    actions.push(Action::WriteNote(Box::new(form)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let topic = RichText::new(one_line(&it.topic)).family(medium());
                    ui.add(Label::new(topic).truncate());
                });
            });
        });
        // A sign that nobody can see gets its code.
        let text = start_of(&it.text, SHORT);
        ui.add(Label::new(with_codes(&text).unwrap_or_else(|| text.into_owned())).wrap());
        ui.add_space(2.0);
        let readers = readers(&it.role, true);
        let by = format!("Written by {}", one_line(&it.by));
        ui.add(Label::new(note(by, p)).wrap()).on_hover_text(format!("Who can read it: {readers}"));
    });
}
