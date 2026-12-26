//! The changes of the database and of one record, with a button to take each one back.

use eframe::egui::{Align, Layout, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{ChangeInfo, FullRecord, History, RecordChange, State, Timestamp, Type, Value};

use crate::app::Action;
use crate::data::{Database, Snapshot};
use crate::delete_history::DeleteHistory;
use crate::grid::{self, LONG, record_name, start_of, with_separators};
use crate::theme::{note, palette};
use crate::ui::{Look, button, caption, card, heading, no_data, problem};

/// The name of this program in the history.
pub const BY: &str = "app";
/// How long a database keeps its history when a person turns it on here.
const DAYS: u32 = 90;
/// The number of changes in the view, and how many more each click gives.
const PAGE: usize = 50;
/// The number of records that an open change shows.
const RECORDS: usize = 25;
/// The number of changes under a record.
const LAST: usize = 5;

/// The view with all changes.
pub struct HistoryView {
    limit: usize,
    /// The change with its records on the page.
    open: Option<u64>,
    error: Option<(u64, String)>,
    /// The dialog that deletes the history.
    pub delete: Option<DeleteHistory>,
}

impl Default for HistoryView {
    fn default() -> Self {
        Self { limit: PAGE, open: None, error: None, delete: None }
    }
}

impl HistoryView {
    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Vec<Action> {
        let p = palette(ui);
        let mut actions = Vec::new();
        heading(ui, "History");
        if !snapshot.can_read_history() {
            ui.add_space(6.0);
            ui.label("This token cannot read the history. It needs the role write.");
            return actions;
        }
        let Some(history) = snapshot.catalog().history else {
            ui.add_space(6.0);
            ui.label("This database does not keep its earlier changes.");
            ui.add_space(8.0);
            if let Some(db) = db.file()
                && button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Keep a history", Look::Main).clicked()
            {
                let result = db.change_alone(|writer| {
                    writer.sign(BY, None);
                    writer.set_history(Some(History { days: Some(DAYS) }))
                });
                actions.push(Action::Changed(match result {
                    Ok(()) => format!("From now on, you can take back a change for {DAYS} days"),
                    Err(error) => error.to_string(),
                }));
            }
            return actions;
        };
        let kept = match history.days {
            Some(days) => format!("Each change stays here for {days} days."),
            None => "Each change stays here.".to_owned(),
        };
        if db.file().is_some() {
            let more = "To take one back is a change too, so nothing is lost.";
            ui.label(note(format!("{kept} {more}"), p));
            ui.add_space(6.0);
            if button(ui, icon::TRASH, "Delete the history", Look::Quiet).clicked() {
                self.delete = Some(DeleteHistory::default());
            }
        } else {
            ui.label(note(kept, p));
        }
        ui.add_space(12.0);
        let changes = match snapshot.changes(self.limit) {
            Ok(changes) => changes,
            Err(error) => {
                no_data(ui, &error);
                return actions;
            }
        };
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for change in &changes {
                card(ui, |ui| self.show_change(ui, db, snapshot, change, &mut actions));
                ui.add_space(8.0);
            }
            if changes.len() == self.limit
                && button(ui, icon::CARET_DOWN, "Show earlier changes", Look::Quiet).clicked()
            {
                self.limit += PAGE;
            }
        });
        actions
    }

    fn show_change(
        &mut self,
        ui: &mut Ui,
        db: &Database,
        snapshot: &Snapshot,
        change: &ChangeInfo,
        actions: &mut Vec<Action>,
    ) {
        let p = palette(ui);
        let is_open = self.open == Some(change.number);
        ui.horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.label(RichText::new(summary(change)).size(15.0));
                show_author(ui, change);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if change.records == 0 {
                    return;
                }
                if !change.schema {
                    take_back(ui, db, change, &mut self.error, actions);
                }
                let (icon, text) =
                    if is_open { (icon::CARET_UP, "Hide") } else { (icon::CARET_DOWN, "Show") };
                if button(ui, icon, text, Look::Ghost).clicked() {
                    self.open = (!is_open).then_some(change.number);
                }
            });
        });
        show_error(ui, &self.error, change);
        if !is_open {
            return;
        }
        let records = match snapshot.changed_records(change.number, RECORDS) {
            Ok(records) => records,
            Err(error) => {
                no_data(ui, &error);
                return;
            }
        };
        let shown = records.len() as u64;
        let mut names: Vec<&str> = records.iter().map(|r| r.collection.as_str()).collect();
        names.dedup();
        ui.horizontal_wrapped(|ui| {
            for name in names {
                let text = format!("See all {name} as they were after this change");
                if ui.link(text).clicked() {
                    let query = format!("{name} as of change {}", change.number);
                    actions.push(Action::Query(query));
                }
            }
        });
        for record in records {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let name = format!("{} {}", record.collection, record.id);
                let still = snapshot.get(&record.collection, record.id).is_ok_and(|r| r.is_some());
                if !still {
                    ui.label(name);
                } else if ui.link(name).clicked() {
                    let (collection, id) = (record.collection.clone(), record.id);
                    actions.push(Action::ShowRecord { collection, id });
                }
                ui.colored_label(p.muted, what(&record));
            });
            show_difference(ui, snapshot, record);
        }
        if change.records > shown {
            ui.add_space(8.0);
            let more = with_separators(&(change.records - shown).to_string());
            ui.label(note(format!("And {more} more records."), p));
        }
    }
}

/// Shows the last changes of a record. `error` is the last answer for a change of this record.
pub fn show_record(
    ui: &mut Ui,
    db: &Database,
    snapshot: &Snapshot,
    (collection, id): (&str, u64),
    error: &mut Option<(u64, String)>,
    actions: &mut Vec<Action>,
) {
    if snapshot.catalog().history.is_none() || !snapshot.can_read_history() {
        return;
    }
    let changes = match snapshot.record_history(collection, id, LAST) {
        Ok(changes) => changes,
        Err(error) => {
            no_data(ui, &error);
            return;
        }
    };
    if changes.is_empty() {
        return;
    }
    ui.add_space(18.0);
    caption(ui, "Changes");
    for record in changes {
        let change = record.change.clone();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(what(&record));
            if !change.schema {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    take_back(ui, db, &change, error, actions);
                });
            }
        });
        show_author(ui, &change);
        show_error(ui, error, &change);
        // All values of a new record are already in the panel.
        if record.before != State::Absent {
            show_difference(ui, snapshot, record);
        }
    }
}

fn take_back(
    ui: &mut Ui,
    db: &Database,
    change: &ChangeInfo,
    error: &mut Option<(u64, String)>,
    actions: &mut Vec<Action>,
) {
    let Some(db) = db.file() else { return };
    let number = change.number;
    let hover = match change.records {
        1 => "Gives this record its earlier values".to_owned(),
        n => format!("Gives all {} records their earlier values", with_separators(&n.to_string())),
    };
    let undo = button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Take back", Look::Quiet);
    if undo.on_hover_text(hover).clicked() {
        let result = db.change_alone(|writer| {
            writer.sign(BY, None);
            writer.undo(number)
        });
        match result {
            Ok(_) => {
                *error = None;
                actions.push(Action::Changed(format!("Took back change {number}")));
            }
            Err(message) => *error = Some((number, message.to_string())),
        }
    }
}

fn show_error(ui: &mut Ui, error: &Option<(u64, String)>, change: &ChangeInfo) {
    if let Some((_, message)) = error.as_ref().filter(|(number, _)| *number == change.number) {
        problem(ui, message);
    }
}

/// Who, when and why.
fn show_author(ui: &mut Ui, change: &ChangeInfo) {
    let p = palette(ui);
    let time = ago(change.at, Timestamp::now());
    let text = change.by.as_ref().map_or_else(|| time.clone(), |by| format!("{by}, {time}"));
    let exact = format!("Change {} at {}", change.number, change.at);
    ui.label(note(&text, p)).on_hover_text(exact);
    if let Some(reason) = &change.reason {
        ui.label(note(format!("Reason: {reason}"), p));
    }
}

fn summary(change: &ChangeInfo) -> String {
    let records = match change.records {
        1 => "1 record".to_owned(),
        n => format!("{} records", with_separators(&n.to_string())),
    };
    match (change.undoes, change.schema, change.records) {
        (Some(number), ..) => format!("Took back change {number}, {records}"),
        (None, true, 0) => "Changed the collections or their rules".to_owned(),
        (None, true, _) => format!("Changed the collections or their rules, and {records}"),
        (None, false, _) => format!("Changed {records}"),
    }
}

fn what(record: &RecordChange) -> &'static str {
    match (&record.before, &record.after) {
        (State::Purged, _) | (_, State::Purged) => "Removed for ever",
        (State::Absent, State::Absent) => "Added and deleted",
        (State::Absent, _) => "Added",
        (_, State::Absent) => "Deleted",
        _ => "Changed",
    }
}

/// Shows each field that has another value after the change.
fn show_difference(ui: &mut Ui, snapshot: &Snapshot, record: RecordChange) {
    let p = palette(ui);
    let fields = |state| match state {
        State::Record(fields) => fields,
        State::Absent | State::Purged => FullRecord::new(),
    };
    let (before, after) = (fields(record.before), fields(record.after));
    let find = |fields: &FullRecord, name: &str| {
        let value = fields.iter().find(|(field, _)| field == name).map(|(_, value)| value.clone());
        value.filter(|value| !value.is_null())
    };
    let (new, old) = (after.iter(), before.iter());
    let names = old.chain(new.filter(|(name, _)| !before.iter().any(|(old, _)| old == name)));
    let schema = snapshot.catalog().collection(&record.collection).ok();
    let show = |name: &str, value: &Value<'_>| {
        let ty = schema.and_then(|s| Some(&s.fields[s.field(name).ok()?].ty));
        match (value, ty) {
            (Value::Int(id), Some(Type::Link(target))) => record_name(snapshot, target, *id),
            (Value::Str(text) | Value::Json(text), _) => start_of(text, LONG).into_owned(),
            _ => grid::text(value, grid::zone(snapshot)),
        }
    };
    for (name, _) in names {
        let (old, new) = (find(&before, name), find(&after, name));
        if old == new {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(name).small().color(p.muted));
            if let Some(old) = &old {
                ui.label(RichText::new(show(name, old)).strikethrough().color(p.muted));
            }
            match &new {
                Some(new) => ui.label(show(name, new)),
                None if after.is_empty() => return,
                None => ui.colored_label(p.muted, "Empty"),
            };
        });
    }
}

/// The time since a change, which is the same in each time zone.
fn ago(at: Timestamp, now: Timestamp) -> String {
    let seconds = now.micros().saturating_sub(at.micros()) / 1_000_000;
    let (count, unit) = match seconds {
        ..60 => return "just now".to_owned(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}
