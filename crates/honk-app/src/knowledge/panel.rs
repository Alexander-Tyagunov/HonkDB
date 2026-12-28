//! One note or record, with all that helps to check it.

use super::*;
use crate::cited::plain;
use crate::notes::{ALSO, SOURCE};

/// The most things of a group. The table has all of them.
const MOST: usize = 50;

impl Knowledge {
    pub(super) fn show_selected(
        &mut self,
        ui: &mut Ui,
        place: Rect,
        graph: &Graph,
        snapshot: &Snapshot,
    ) -> Option<Action> {
        let node = self.selected?;
        let shown = graph.nodes.get(node)?;
        let mut action: Option<Action> = None;
        let mut next = None;
        let mut is_closed = false;
        let mut is_in_graph = false;
        let panel = ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            let panel = floating(ui, |ui| {
                ui.set_width(place.width() - 22.0);
                let kind = match shown.kind {
                    Kind::Cloud if shown.collection.is_some() => "Collection",
                    Kind::Cloud => "Database",
                    Kind::Record => "Record",
                    Kind::Note => "Note",
                };
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    caption(ui, kind);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        is_closed = icon_button(ui, icon::X, "Close").clicked();
                    });
                });
                let frame = Frame::new().inner_margin(Margin::symmetric(6, 0));
                let most = place.height() - 74.0;
                // The bar shows that there is more, also without the pointer.
                ui.spacing_mut().scroll.dormant_handle_opacity = 0.6;
                ScrollArea::vertical().max_height(most).show(ui, |ui| {
                    frame.show(ui, |ui| {
                        action = show_thing(ui, node, graph, snapshot);
                        if shown.kind == Kind::Record
                            && button(ui, icon::PATH, "Show what an agent gets here", Button::Quiet)
                                .clicked()
                        {
                            self.start = shown.collection.clone().map(|of| (of, shown.id));
                            self.is_asked = true;
                            self.answer = None;
                            self.text.clear();
                        }
                        if self.form == Form::List {
                            ui.add_space(8.0);
                            let show = button(ui, icon::GRAPH, "Show in the graph", Button::Quiet);
                            is_in_graph = show.clicked();
                        }
                    });
                    next = show_around(ui, node, graph, snapshot);
                });
            });
            panel.response.rect
        });
        self.panels.push(panel.inner);
        if is_closed {
            self.selected = None;
        }
        if is_in_graph {
            self.form = Form::Graph;
        }
        if next.is_some() {
            self.select(graph, next);
        }
        action
    }
}

/// The things around a note or a record, in groups. Returns the one that the person selected.
fn show_around(ui: &mut Ui, node: usize, graph: &Graph, snapshot: &Snapshot) -> Option<usize> {
    let is_note = graph.note(node).is_some();
    let mut next = None;
    ui.spacing_mut().item_spacing.y = 1.0;
    for (by, name) in [
        (By::About, if is_note { "About this record" } else { "Notes about it" }),
        (By::Cites, if is_note { "Records that it cites" } else { "Notes that cite it" }),
        (By::Link, "Linked to"),
    ] {
        let others = graph.around(node).filter(|(link, _)| graph.kinds[*link] == by);
        next = next.or(show_group(ui, name, others.map(|(_, other)| other), graph, snapshot));
    }
    if graph.nodes[node].kind == Kind::Cloud {
        // The pinned ones and then the newest ones, as an agent gets them.
        let mut notes: Vec<usize> = graph.notes_of(node).collect();
        let key = |n: &usize| graph.note(*n).map(|note| (note.pinned, note.updated));
        notes.sort_by_key(|n| std::cmp::Reverse(key(n)));
        next = next.or(show_group(ui, "Notes", notes.into_iter(), graph, snapshot));
    }
    next
}

/// Things with a name over them. Returns the selected one.
fn show_group(
    ui: &mut Ui,
    name: &str,
    others: impl Iterator<Item = usize>,
    graph: &Graph,
    snapshot: &Snapshot,
) -> Option<usize> {
    let (mut next, mut count) = (None, 0);
    for other in others {
        count += 1;
        if count > MOST {
            continue;
        }
        if count == 1 {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                caption(ui, name);
            });
        }
        let it = &graph.nodes[other];
        let (sign, name) = match (graph.note(other), &it.collection) {
            (Some(note), _) => (icon::NOTE, note.topic.clone()),
            (None, Some(of)) => (icon::TABLE, record_name(snapshot, of, it.id as i64)),
            (None, None) => continue,
        };
        let about = it.collection.as_deref().unwrap_or_default();
        if nav(ui, sign, &plain_line(&name), about, false) {
            next = Some(other);
        }
    }
    if count > MOST {
        ui.label(note(format!("{} more", count - MOST), palette(ui)));
    }
    next
}

/// One selected thing, and what a person can do with it.
fn show_thing(ui: &mut Ui, node: usize, graph: &Graph, snapshot: &Snapshot) -> Option<Action> {
    let p = palette(ui);
    let it = &graph.nodes[node];
    if let Some(note) = graph.note(node) {
        show_note(ui, note, snapshot);
        ui.add_space(8.0);
        let correct = snapshot.note_right() == NoteRight::Write
            && button(ui, icon::PENCIL_SIMPLE, "Correct", Button::Quiet).clicked();
        return correct.then(|| Action::WriteNote(Box::new(NoteForm::correct(note, snapshot))));
    }
    let Some(collection) = &it.collection else {
        ui.label(title("Whole database", 18.0));
        return None;
    };
    if it.kind == Kind::Cloud {
        ui.label(title(collection, 18.0));
        let count = with_separators(&graph.notes_of(node).count().to_string());
        ui.label(note(format!("Notes: {count}"), p));
        ui.add_space(6.0);
        let open = button(ui, icon::TABLE, "Open the collection", Button::Quiet).clicked();
        let (collection, filter) = (collection.clone(), String::new());
        return open.then_some(Action::Browse { collection, filter });
    }
    ui.label(title(plain_line(&record_name(snapshot, collection, it.id as i64)), 18.0));
    ui.label(note(format!("Record {} in {collection}", it.id), p));
    ui.add_space(6.0);
    let open = button(ui, icon::TABLE, "Open the record", Button::Quiet).clicked();
    open.then(|| Action::ShowNotes { collection: collection.clone(), id: it.id })
}

/// A note with all that helps to check it. Its text comes from its writer, so it is only shown.
fn show_note(ui: &mut Ui, it: &Note, snapshot: &Snapshot) {
    let p = palette(ui);
    ui.add(Label::new(title(plain_line(&it.topic), 18.0)).wrap());
    let about = it
        .about
        .as_deref()
        .map_or("About the whole database".into(), |about| format!("About {about}"));
    ui.label(note(about, p));
    ui.add_space(6.0);
    ui.add(Label::new(RichText::new(plain(&it.text))).wrap());
    ui.add_space(10.0);
    let zone = grid::zone(snapshot);
    let time = |time| {
        let text = grid::text(&honk_core::Value::Timestamp(time), zone);
        // The minute is enough here.
        text.chars().take(16).collect::<String>().replace('T', " ")
    };
    let mut rows = vec![
        ("Written by", format!("{} ({})", it.by, it.role)),
        ("Changed", format!("{}, version {}", time(it.updated), it.version)),
        ("Who can read it", readers(&it.role, it.record.is_some())),
    ];
    if let Some(space) = &it.space {
        // This is no protection, so the name does not say "only".
        rows.push(("Space", space.clone()));
    }
    if let Some(also) = &it.also {
        rows.push((ALSO, also.clone()));
    }
    if let Some(source) = &it.source {
        rows.push((SOURCE, source.clone()));
    }
    if it.pinned {
        rows.push(("Pinned", "It comes first when an agent asks without a question".into()));
    }
    if let Some(until) = it.until {
        rows.push(("Until", time(until)));
    }
    for (name, value) in rows {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(92.0, 0.0), |ui| {
                ui.set_width(92.0);
                ui.label(note(name, p));
            });
            ui.add(Label::new(RichText::new(plain_line(&value)).size(12.5)).wrap());
        });
    }
}
