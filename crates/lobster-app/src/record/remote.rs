//! Saves and deletes a record of a database on another computer.
//!
//! The server compares the values that the person saw in the transaction of the change. The app sends a
//! change one time. When no answer comes, nobody knows if it was saved, so the person must load the record
//! again before the next try.

use std::collections::HashMap;

use eframe::egui::{RichText, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Collection, Error, ErrorCode, Type, Value, Zone};
use serde_json::{Map, Value as Json, json};

use super::save::{Saved, Start, is_edited};
use super::{CHANGED, GONE, NOT_DELETED, PanelAnswer, RecordPanel};
use crate::app::Action;
use crate::cloud::{Cloud, Written};
use crate::data::Snapshot;
use crate::grid;
use crate::task::{self, Task, finished};
use crate::theme::palette;
use crate::ui::{Look, button};

const FILES: &str = "The app cannot change a file on another computer yet. The web app can.";
const NOT_COMPARED: &str = "This collection has no field that the server can compare, so the app does not change its records. The \
     web app can.";
const UNKNOWN_FIELD: &str = "This record has a field that this version of the app does not know. The app cannot show or compare it. \
     A newer version can.";
const OTHER_FIELDS: &str = "The fields of this collection changed while you edited. Copy what you need, and discard these changes.";

/// A request that has no answer yet.
pub(super) struct Sending {
    task: Task<Saved>,
    what: What,
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Save,
    Delete,
    /// Reads the record after an answer that did not come.
    Load,
}

impl task::Answer for Saved {
    fn fault(text: &'static str) -> Self {
        Self::Unknown(text.into())
    }
}

/// The JSON of a value, in the form of the answers of the server.
fn exact(value: &Value<'_>, ty: &Type) -> Json {
    let mut text = String::new();
    value.write_exact_json(ty, &mut text);
    serde_json::from_str(&text).unwrap_or_default()
}

/// The values that the person saw, without those that the server cannot compare. A file has its SHA-256.
fn expected<'v>(
    schema: &Collection,
    seen: impl IntoIterator<Item = &'v Value<'static>>,
) -> Map<String, Json> {
    let fields = schema.fields.iter().zip(seen).filter(|(field, _)| field.ty != Type::Json);
    let value = |(field, value): (&lobster_core::Field, &Value<'_>)| {
        let json = match value {
            Value::File(file) => file.sha256_text().into(),
            other => exact(other, &field.ty),
        };
        (field.name.clone(), json)
    };
    fields.map(value).collect()
}

/// The change for the fields that the person edited. `None` when there is nothing to save.
fn change(
    schema: &Collection,
    id: Option<u64>,
    draft: &[String],
    start: &Start,
    zone: Zone,
) -> lobster_core::Result<Option<Json>> {
    let mut record = Map::new();
    for (f, (field, text)) in schema.fields.iter().zip(draft).enumerate() {
        let is_own = field.auto.is_some() || field.ty == Type::File;
        if is_own || !is_edited(f, text, start, &HashMap::new()) {
            continue;
        }
        if !text.is_empty() {
            let value = Value::from_text(text, &field.ty, zone)?;
            record.insert(field.name.clone(), exact(&value, &field.ty));
        } else if id.is_some() || field.default.is_some() {
            // In a new record, the server fills a field that is not there.
            record.insert(field.name.clone(), Json::Null);
        }
    }
    let name = &schema.name;
    Ok(match id {
        None => Some(json!({ "op": "insert", "collection": name, "record": record })),
        Some(_) if record.is_empty() => None,
        Some(id) => Some(json!({
            "op": "update", "collection": name, "id": id.to_string(), "record": record,
            "expected": expected(schema, start.iter().map(|(_, value)| value)),
        })),
    })
}

/// Sends the change and says what happened to the record.
fn send(cloud: &Cloud, name: &str, id: Option<u64>, change: &Json) -> Saved {
    let error = match cloud.write((name, id), change) {
        Written::Unknown(why) => return Saved::Unknown(why),
        Written::Refused(error) => error,
        Written::Saved(answer) => {
            let new = answer["inserted_ids"][0].as_str().and_then(|id| id.parse().ok());
            return match id.or(new) {
                Some(id) => Saved::Done(id),
                None => Saved::Unknown("The answer of the server has no id.".into()),
            };
        }
    };
    let code = if let Error::Input(error) = &error { error.code } else { ErrorCode::default() };
    match (code, id) {
        (ErrorCode::RecordNotFound, Some(_)) => Saved::Gone,
        (ErrorCode::RecordChanged, Some(id)) => match load(cloud, name, id) {
            Saved::Refused(why) => Saved::Refused(format!("{NOT_SAVED} {why}")),
            other => other,
        },
        _ => Saved::Refused(error.to_string()),
    }
}

/// The values of a record now.
fn load(cloud: &Cloud, name: &str, id: u64) -> Saved {
    let snapshot = Snapshot::Cloud(cloud.read());
    let read = || {
        let fields = &snapshot.catalog().collection(name)?.fields;
        let Some(record) = snapshot.get(name, id)? else { return Ok(Saved::Gone) };
        let values = fields.iter().map(|field| Ok(record.value(&field.name)?.into_owned()));
        Ok::<_, Error>(Saved::Changed(values.collect::<lobster_core::Result<_>>()?))
    };
    read().unwrap_or_else(|error| Saved::Refused(format!("The record cannot be read now: {error}")))
}

impl RecordPanel {
    fn send(&mut self, ui: &Ui, what: What, work: impl FnOnce() -> Saved + Send + 'static) {
        self.error = None;
        self.sending = Some(Sending { task: Task::start(ui.ctx(), work), what });
    }

    /// Takes the answer of the server, when it is there.
    pub(super) fn take_answer(&mut self, ui: &Ui, snapshot: &Snapshot, answer: &mut PanelAnswer) {
        let Some(Sending { task, what }) = self.sending.take() else { return };
        let mut slot = Some(task);
        let Some(saved) = finished(&mut slot) else {
            self.sending = slot.map(|task| Sending { task, what });
            return;
        };
        let was_unknown = std::mem::take(&mut self.is_unknown);
        let name = self.collection.clone();
        match (what, saved) {
            (What::Save, Saved::Done(id)) => {
                self.end_edit(Some(id));
                let message = format!("Saved record {id} in {name}");
                answer.actions.push(Action::Changed(message));
            }
            (_, Saved::Done(id)) => {
                answer.close = true;
                answer.actions.push(Action::Changed(format!("Deleted record {id} from {name}")));
            }
            (What::Delete, Saved::Changed(_)) => {
                self.error = Some(NOT_DELETED.into());
                answer.actions.push(Action::Reload);
            }
            (_, Saved::Changed(now)) => {
                self.take_values(now, grid::zone(snapshot));
                let draft = self.draft.iter().flatten().enumerate();
                let is_same = draft
                    .into_iter()
                    .all(|(f, text)| !is_edited(f, text, &self.start, &self.files));
                if was_unknown && is_same {
                    self.end_edit(self.id);
                    answer.actions.push(Action::Changed("The change was saved".into()));
                } else {
                    self.error = Some(if was_unknown { NOT_THERE } else { CHANGED }.into());
                }
            }
            (What::Delete, Saved::Gone) => {
                answer.close = true;
                answer.actions.push(Action::Changed("The record was deleted already".into()));
            }
            (_, Saved::Gone) => self.error = Some(GONE.into()),
            (_, Saved::Refused(error)) => {
                // Without its values, the record is as unknown as before.
                self.is_unknown = was_unknown;
                self.error = Some(error);
            }
            (_, Saved::Unknown(why)) => {
                self.is_unknown = self.draft.is_some();
                self.error = Some(format!("{UNKNOWN} {why}"));
                answer.actions.push(Action::Reload);
            }
        }
        ui.ctx().request_repaint();
    }

    fn end_edit(&mut self, id: Option<u64>) {
        self.id = id;
        self.draft = None;
        self.files.clear();
        self.error = None;
    }

    /// Asks before a delete on another computer.
    pub(super) fn show_remote_delete(
        &mut self,
        ui: &mut Ui,
        cloud: &Cloud,
        catalog: &Catalog,
        id: u64,
    ) {
        if self.sending.is_some() {
            ui.spinner();
        }
        let Some(seen) = self.asks_delete.take() else { return };
        let Ok(schema) = catalog.collection(&self.collection) else { return };
        let expected = expected(schema, &seen);
        if expected.is_empty() {
            self.error = Some(NOT_COMPARED.into());
            return;
        }
        ui.label(format!("Delete this record from the database on {}?", cloud.place().host));
        if schema.fields.iter().any(|field| field.ty == Type::Json) {
            let text =
                "The server does not compare the fields with JSON. Somebody can have changed them.";
            ui.label(RichText::new(text).color(palette(ui).muted));
        }
        if cloud.read().schema().with_unknown.contains(&self.collection) {
            ui.label(RichText::new(UNKNOWN_FIELD).color(palette(ui).muted));
        }
        ui.horizontal_wrapped(|ui| {
            if button(ui, "", "Delete record", Look::Danger).clicked() {
                let (cloud, name) = (cloud.clone(), self.collection.clone());
                let change = json!({
                    "op": "delete", "collection": name, "id": id.to_string(), "expected": expected,
                });
                self.send(ui, What::Delete, move || send(&cloud, &name, Some(id), &change));
            } else if !button(ui, "", "Keep it", Look::Quiet).clicked() {
                self.asks_delete = Some(seen);
            }
        });
        ui.add_space(10.0);
    }

    /// The buttons of the form for a record on another computer.
    pub(super) fn show_remote_buttons(
        &mut self,
        ui: &mut Ui,
        cloud: &Cloud,
        schema: &Collection,
        answer: &mut PanelAnswer,
    ) {
        let host = &cloud.place().host;
        if self.sending.is_some() {
            ui.spinner();
            ui.label(format!("Waiting for {host}"));
            return;
        }
        ui.label(RichText::new(format!("In the database on {host}")).color(palette(ui).muted));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if self.is_unknown {
                self.show_load(ui, cloud, answer);
            } else {
                let text = if self.id.is_some() { "Save changes" } else { "Save record" };
                if button(ui, "", text, Look::Main).clicked() {
                    self.save_remote(ui, cloud, schema);
                }
            }
            if button(ui, "", "Discard", Look::Quiet).clicked() {
                self.is_unknown = false;
                self.end_edit(self.id);
                answer.close = self.id.is_none();
            }
        });
    }

    /// After an answer that did not come, the person sees the data of now before the next try.
    fn show_load(&mut self, ui: &mut Ui, cloud: &Cloud, answer: &mut PanelAnswer) {
        let Some(id) = self.id else {
            let text = "I looked, and the record is not there";
            if button(ui, icon::ARROWS_CLOCKWISE, "Refresh the list", Look::Quiet).clicked() {
                answer.actions.push(Action::Reload);
            }
            if button(ui, "", text, Look::Quiet).clicked() {
                self.is_unknown = false;
                self.error = None;
            }
            return;
        };
        if button(ui, icon::ARROWS_CLOCKWISE, "Load the record again", Look::Main).clicked() {
            let (cloud, name) = (cloud.clone(), self.collection.clone());
            self.send(ui, What::Load, move || load(&cloud, &name, id));
            self.is_unknown = true;
        }
    }

    fn save_remote(&mut self, ui: &Ui, cloud: &Cloud, schema: &Collection) {
        // The numbers of a server are only positions, so the names say if the fields are the same.
        let seen = self.seen.as_ref().and_then(|seen| seen.collection(&schema.name).ok());
        let mut now = schema.fields.iter().map(|field| (&field.name, &field.ty));
        let is_same = seen
            .is_some_and(|seen| seen.fields.iter().all(|f| now.next() == Some((&f.name, &f.ty))));
        if !is_same {
            self.error = Some(OTHER_FIELDS.into());
            return;
        }
        let zone = match cloud.read().schema().catalog.zone() {
            Ok(zone) => zone,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        let draft = self.draft.as_deref().unwrap_or_default();
        match change(schema, self.id, draft, &self.start, zone) {
            Ok(None) => self.end_edit(self.id),
            Ok(Some(change)) if change["expected"].as_object().is_some_and(Map::is_empty) => {
                self.error = Some(NOT_COMPARED.into());
            }
            Ok(Some(change)) => {
                let (cloud, name, id) = (cloud.clone(), schema.name.clone(), self.id);
                self.send(ui, What::Save, move || send(&cloud, &name, id, &change));
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
}

/// Shows the file of a field that the form cannot change.
pub(super) fn show_file(ui: &mut Ui, text: &str) {
    ui.label(if text.is_empty() { "No file" } else { text }).on_hover_text(FILES);
}

const NOT_SAVED: &str = "Nothing was saved: somebody changed this record.";
const UNKNOWN: &str = "No answer came, so nobody knows if this change was saved. Look at the data before you try again.";
const NOT_THERE: &str = "The change was not saved. The form shows the record as it is now, with your edits. Save \
    again, or discard them.";
