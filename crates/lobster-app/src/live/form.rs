//! The form of a live view. The person first sees each name and the numbers that go out, and then
//! publishes exactly these settings.

use eframe::egui::{Align, Grid, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_plot::Plot;
use lobster_views::{
    Act, Draft, EVERY, Id, Preview, Publish, RECOMMENDED_DAYS, Settings, is_hidden,
};

use super::board::Board;
use super::{plain, text_of};
use crate::cloud::Lost;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, caption, picker, problem};

/// The server has the same limit.
const MOST_TITLE: usize = 120;
/// The height of the window that the settings and the numbers cannot have.
const AROUND: f32 = 400.0;
const DAYS: [(Option<u16>, &str); 4] = [
    (Some(30), "After 30 days"),
    (Some(90), "After 90 days"),
    (Some(RECOMMENDED_DAYS), "After one year"),
    (None, "Never"),
];

pub struct ViewForm {
    /// The view that gets the new settings.
    id: Option<Id>,
    pub draft: Draft,
    pub website: String,
    looking: Option<Task<Result<Seen, String>>>,
    /// What goes out. It counts only while the settings are the same.
    seen: Option<Seen>,
    /// The person agreed to the warning.
    is_public: bool,
    /// The next frame scrolls to the numbers.
    is_new: bool,
    publishing: Option<Task<Result<Id, Lost>>>,
    error: Option<String>,
}

struct Seen {
    draft: Draft,
    preview: Preview,
}

/// What the form wants after a frame.
#[derive(PartialEq)]
pub enum Outcome {
    Open,
    Closed,
    /// It is published, or nobody knows. The list says it.
    Done,
}

impl ViewForm {
    pub fn new(name: &str, collection: String, plot: &Plot) -> Self {
        let title = name.chars().filter(|c| !is_hidden(*c)).take(MOST_TITLE).collect();
        let plot = Settings::of(plot);
        let (refresh_minutes, days) = (60, Some(RECOMMENDED_DAYS));
        let website = None;
        Self::of(
            None,
            Draft { title, collection, plot, website, refresh_minutes, is_exact: false, days },
        )
    }

    /// The form for a view that is there.
    pub fn change(id: Id, draft: Draft) -> Self {
        Self::of(Some(id), draft)
    }

    fn of(id: Option<Id>, draft: Draft) -> Self {
        Self {
            id,
            website: draft.website.clone().unwrap_or_default(),
            draft,
            looking: None,
            seen: None,
            is_public: false,
            is_new: false,
            publishing: None,
            error: None,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.looking.is_none() && self.publishing.is_none()
    }

    pub fn show(&mut self, ui: &mut Ui, board: &Board) -> Outcome {
        match finished(&mut self.looking) {
            Some(Ok(seen)) => {
                (self.seen, self.is_public, self.is_new) = (Some(seen), false, true);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        match finished(&mut self.publishing) {
            Some(Ok(_)) => return Outcome::Done,
            Some(Err(lost)) => {
                self.error = Some(text_of(lost));
                // The next yes is for new numbers.
                self.seen = None;
            }
            None => {}
        }
        // The names and the numbers can be longer than the window, and the buttons are always there.
        let room = (ui.ctx().content_rect().height() - AROUND).max(120.0);
        let area = ScrollArea::vertical().max_height(room).min_scrolled_height(room);
        area.show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 12.0);
            // The settings stay the same while the program publishes them.
            ui.add_enabled_ui(self.publishing.is_none(), |ui| self.show_settings(ui));
            if let Some(seen) = &self.seen {
                ui.add_space(8.0);
                if std::mem::take(&mut self.is_new) {
                    ui.scroll_to_cursor(Some(Align::Min));
                }
                show_seen(ui, &seen.preview);
            }
        });
        if let Some(seen) = &self.seen {
            ui.add_space(6.0);
            let public = "Everybody who can reach the page can read and copy it, without an account. \
                          Your network decides who that is.";
            ui.label(title(public, 14.0));
            if let Some(warning) = &seen.preview.warning {
                ui.checkbox(&mut self.is_public, warning);
            }
        }
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        ui.add_space(12.0);
        self.show_buttons(ui, board)
    }

    fn show_settings(&mut self, ui: &mut Ui) {
        let Draft { title, refresh_minutes, is_exact, days, .. } = &mut self.draft;
        caption(ui, "Title that readers see");
        ui.add(TextEdit::singleline(title).char_limit(MOST_TITLE).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                caption(ui, "New numbers");
                let own = EVERY.iter().find(|(minutes, _)| minutes == refresh_minutes);
                let list = picker("refresh of a view").width(180.0);
                list.selected_text(own.map_or("", |(_, text)| *text)).show_ui(ui, |ui| {
                    for (minutes, text) in EVERY {
                        ui.selectable_value(refresh_minutes, minutes, text);
                    }
                });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                caption(ui, "Ends");
                let own = DAYS.iter().find(|(own, _)| own == days).map(|(_, text)| *text);
                let other = days.map(|days| format!("After {days} days")).unwrap_or_default();
                let list = picker("end of a view").width(180.0);
                list.selected_text(own.unwrap_or(&other)).show_ui(ui, |ui| {
                    for (own, text) in DAYS {
                        ui.selectable_value(days, own, text);
                    }
                });
            });
        });
        caption(ui, "A website that shows it inside its own page, if there is one");
        let input = TextEdit::singleline(&mut self.website).hint_text("https://shop.example");
        ui.add(input.desired_width(f32::INFINITY));
        ui.checkbox(is_exact, "Show the digits of the chart, and not only two of each number");
        let website = self.website.trim();
        self.draft.website = (!website.is_empty()).then(|| website.to_owned());
        // The person publishes exactly what they saw.
        self.seen = self.seen.take().filter(|seen| seen.draft == self.draft);
    }

    fn show_buttons(&mut self, ui: &mut Ui, board: &Board) -> Outcome {
        if !self.is_ready() {
            ui.spinner();
            return Outcome::Open;
        }
        let mut outcome = Outcome::Open;
        ui.horizontal(|ui| {
            if let Some(seen) = &self.seen {
                let can_publish = seen.preview.warning.is_none() || self.is_public;
                let text = if self.id.is_some() { "Publish the change" } else { "Publish" };
                let publish = ui.add_enabled_ui(can_publish, |ui| {
                    button(ui, icon::BROADCAST, text, Look::Main).clicked()
                });
                if publish.inner {
                    self.publish(ui, board);
                }
            } else if button(ui, icon::EYE, "See what goes out", Look::Main).clicked() {
                self.error = None;
                let (board, draft) = (board.clone(), self.draft.clone());
                self.looking = Some(Task::start(ui.ctx(), move || {
                    let preview = board.preview(Act::Preview { draft: draft.clone() })?;
                    Ok(Seen { draft, preview })
                }));
            }
            if button(ui, "", "Cancel", Look::Ghost).clicked() {
                outcome = Outcome::Closed;
            }
        });
        outcome
    }

    fn publish(&mut self, ui: &Ui, board: &Board) {
        let Some(Seen { draft, preview }) = &self.seen else { return };
        let publish = Publish {
            id: self.id.clone(),
            draft: draft.clone(),
            confirmed: preview.confirmed.clone(),
            is_public: self.is_public,
        };
        let board = board.clone();
        self.error = None;
        let work = Task::start(ui.ctx(), move || board.change(Act::Publish(publish)));
        self.publishing = Some(work.on_fault(CHANGE_FAULT));
    }
}

/// The names and the numbers for readers.
fn show_seen(ui: &mut Ui, preview: &Preview) {
    let p = palette(ui);
    ui.label(title("Readers see these numbers", 15.0));
    let table = ScrollArea::both().max_height(180.0).id_salt("numbers of a view");
    table.show(ui, |ui| {
        Grid::new("numbers of a view").striped(true).spacing([24.0, 4.0]).show(ui, |ui| {
            for name in &preview.columns {
                caption(ui, &plain(name));
            }
            ui.end_row();
            for row in &preview.rows {
                for cell in row {
                    ui.label(plain(cell));
                }
                ui.end_row();
            }
        });
    });
    let rest = preview.count.saturating_sub(preview.rows.len());
    if rest > 0 {
        ui.label(note(format!("And {rest} more rows."), p));
    }
    let few = "Groups with fewer than 5 records are not shown.";
    ui.add_space(4.0);
    ui.label(note(format!("{} {few}", preview.rounding), p));
    if preview.names.is_empty() {
        let text = "The names above are periods of time or choices of a field, and no texts from \
                    records.";
        ui.label(note(text, p));
    } else {
        ui.add_space(6.0);
        ui.label(title("These names go out", 15.0));
        ui.label(plain(&preview.names.join(", ")));
        let text = "A name that comes later goes into Other until you publish again.";
        ui.label(note(text, p));
    }
}
