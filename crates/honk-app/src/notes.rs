//! The notes about one record on its panel, and who can read a note.

mod form;

use std::time::Duration;

use eframe::egui::{Align, Frame, Label, Layout, Margin, RichText, Ui};
use egui_phosphor::regular as icon;
use honk_core::{Note, NoteRight, Recall, Vector};

use crate::app::Action;
use crate::cited::{plain, plain_line};
use crate::data::Snapshot;
use crate::grid::{name_in, start_of};
use crate::theme::{medium, note, palette};
use crate::ui::{Look, button, caption, icon_button, problem};

pub use form::NoteForm;

/// The names of the parts that a note can have.
pub const ALSO: &str = "Other words for a search";
pub const SOURCE: &str = "Source, not checked";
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
            (Some(of), Some((id, name))) => name_in(&plain_line(name), of, *id),
            (Some(of), None) => format!("the collection {of}"),
            (None, _) => "the whole database".into(),
        }
    }
}

/// The meaning of a text, from the model in this program. The command and the server use the same one, so
/// an agent and this app find the same notes.
pub fn vector_of(text: &str) -> Option<Vector> {
    let values = honk_meaning::meaning(text)?;
    Some(Vector { model: honk_meaning::MODEL.to_owned(), values })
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
        // It reads the notes of a file only.
        let Some(file) = snapshot.file() else { return };
        let right = snapshot.note_right();
        if right == NoteRight::None {
            return;
        }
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
            let found = file.recall(&wanted).and_then(|found| {
                let notes: Vec<Note> = found.notes.into_iter().filter(own).collect();
                let count = file.count_notes(collection, &[id], true, Some(TIMEOUT))?;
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
                    show_short(ui, it, snapshot, actions);
                }
                if found.more > 0 {
                    let more = format!("{} more in the graph", found.more);
                    ui.label(note(more, palette(ui)));
                }
            }
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if right == NoteRight::Write
                && button(ui, icon::PLUS, "Add a note", Look::Quiet).clicked()
            {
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
fn show_short(ui: &mut Ui, it: &Note, snapshot: &Snapshot, actions: &mut Vec<Action>) {
    let p = palette(ui);
    let frame = Frame::new().fill(p.quiet).corner_radius(8).inner_margin(Margin::symmetric(10, 8));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = format!("Correct {}", plain_line(&start_of(&it.topic, 60)));
                if snapshot.note_right() == NoteRight::Write
                    && icon_button(ui, icon::PENCIL_SIMPLE, &hint).clicked()
                {
                    let form = NoteForm::correct(it, snapshot);
                    actions.push(Action::WriteNote(Box::new(form)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let topic = RichText::new(plain_line(&it.topic)).family(medium());
                    ui.add(Label::new(topic).truncate());
                });
            });
        });
        // A sign that nobody can see gets its code.
        ui.add(Label::new(plain(&start_of(&it.text, SHORT))).wrap());
        ui.add_space(2.0);
        for (name, text) in [(ALSO, &it.also), (SOURCE, &it.source)] {
            if let Some(text) = text {
                let text = format!("{name}: {}", plain_line(&start_of(text, SHORT)));
                ui.add(Label::new(note(text, p)).wrap());
            }
        }
        let readers = readers(&it.role, true);
        let by = format!("Written by {}", plain_line(&it.by));
        ui.add(Label::new(note(by, p)).wrap()).on_hover_text(format!("Who can read it: {readers}"));
    });
}
