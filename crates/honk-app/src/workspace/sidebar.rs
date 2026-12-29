//! The left side of the window: the database, its views, and all databases with their collections.

use eframe::egui::{Align2, FontId, Popup, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;

use super::{View, Workspace};
use honk_core::NoteRight;

use crate::app::Action;
use crate::command::Command;
use crate::data::Snapshot;
use crate::help;
use crate::label::Colored;
use crate::mascot;
use crate::theme::{icons, palette, strong};
use crate::tree::{DOT, Listed, Pick, Shown, Tree, sidebar};
use crate::ui::{HOVER, Look, button, end_of_line, nav, start_of_line};

const ICON: f32 = 22.0;

impl Workspace {
    pub(super) fn show_sidebar(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        databases: &Tree,
        actions: &mut Vec<Action>,
    ) {
        sidebar(ui, |ui| {
            if let Some(command) = self.show_database(ui, snapshot, databases.current()) {
                actions.extend(self.obey(command, snapshot));
            }
            ui.add_space(14.0);
            let key = if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl K" };
            if nav(ui, icon::MAGNIFYING_GLASS, "Go to", key, false) {
                self.menu.open();
            }
            if nav(ui, icon::TERMINAL_WINDOW, "Ask a query", "", self.view == View::Query) {
                self.view = View::Query;
            }
            let is_file = self.db.file().is_some();
            if is_file
                && nav(ui, icon::DOWNLOAD_SIMPLE, "Import a file", "", self.view == View::Import)
            {
                self.view = View::Import;
            }
            let can_read_notes = snapshot.note_right() != NoteRight::None;
            if can_read_notes && nav(ui, icon::GRAPH, "Knowledge", "", self.view == View::Knowledge)
            {
                self.view = View::Knowledge;
            }
            let is_history = self.view == View::History;
            if nav(ui, icon::CLOCK_COUNTER_CLOCKWISE, "History", "", is_history) {
                self.view = View::History;
            }
            if nav(ui, icon::BROADCAST, "Live views", "", self.view == View::LiveViews) {
                self.open_live();
            }
            // Other programs change this database, and the app does not see it.
            if !is_file && nav(ui, icon::ARROWS_CLOCKWISE, "Refresh", "", false) {
                actions.push(Action::Reload);
            }
            ui.add_space(16.0);
            let is_old = self.db.file().is_some_and(honk_core::Database::is_old_format);
            let collection = self.records.as_ref().filter(|_| self.view.is_collection());
            let shown = Shown { snapshot, collection: collection.map(|r| r.collection.as_str()) };
            match databases.show(ui, if is_old { 108.0 } else { 70.0 }, Some(&shown)) {
                Some(Pick::Collection(key, name)) if databases.is_shown(key) => {
                    self.open_collection(name);
                }
                Some(Pick::NewCollection) => {
                    self.new_collection.get_or_insert_default();
                }
                Some(pick) => actions.push(Action::Database(pick)),
                None => {}
            }
            ui.add_space(10.0);
            let hint = "Writes the file again, so that it can have choices, rules and a history. \
                        The earlier file stays next to it, with the ending .before-upgrade.";
            if is_old {
                if button(ui, icon::ARROW_FAT_UP, "Upgrade the file", Look::Main)
                    .on_hover_text(hint)
                    .clicked()
                {
                    actions.push(Action::Upgrade);
                }
                ui.add_space(8.0);
            }
            // Only a file on this computer has a Web view here.
            if is_file && nav(ui, icon::BROWSER, "Open Web view", "", false) {
                actions.extend(self.open_web_view());
            }
            if nav(ui, icon::QUESTION, "Help", "", self.view == View::Help)
                && self.view != View::Help
            {
                self.open_help(help::section_for(self.view));
            }
        });
    }

    /// The name of the file or of the other computer, and the menu for the whole database behind it. A name that the
    /// person gave stands over the real one and never replaces it.
    fn show_database(
        &self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        listed: Option<&Listed>,
    ) -> Option<Command> {
        let p = palette(ui);
        let size = vec2(ui.available_width(), 36.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let label = listed.map(|listed| &listed.label);
        let given = label.map_or("", |label| label.name.as_str());
        let tint = label.and_then(|label| label.color);
        let mut name = format!("Database {}", self.file_name);
        if !given.is_empty() {
            name = format!("{name}, {given}");
        }
        if let Some(tint) = tint {
            name = format!("{name}, {}", tint.name().to_lowercase());
        }
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        let is_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
        if response.hovered() || response.has_focus() || is_open {
            ui.painter().rect_filled(rect, 7.0, p.ink.gamma_multiply(HOVER));
        }
        let place = rect.shrink2(vec2(8.0, (rect.height() - ICON) / 2.0));
        let is_file = self.db.file().is_some();
        if is_file {
            mascot::show_icon(&mut ui.new_child(UiBuilder::new().max_rect(place)), ICON);
        } else {
            // A person sees at any time that this is not a file here.
            let at = pos2(place.left() + ICON / 2.0, place.center().y);
            let font = FontId::new(ICON, icons());
            ui.painter().text(at, Align2::CENTER_CENTER, icon::CLOUD, font, p.live);
        }
        let y = rect.center().y;
        let mut clip = rect;
        clip.max.x -= 26.0;
        if let Some(tint) = tint {
            // Next to the name that the person gave, so that the real one has all of its line.
            let up = if given.is_empty() { 0.0 } else { 7.0 };
            let at = pos2(clip.right() - 8.0, y - up);
            ui.painter().circle_filled(at, DOT, tint.color(p));
            if given.is_empty() {
                clip.max.x -= 18.0;
            }
        }
        let at = pos2(rect.left() + ICON + 18.0, y);
        let font = FontId::new(14.0, strong());
        let painter = ui.painter();
        let inside = painter.with_clip_rect(clip);
        if !given.is_empty() {
            let room = clip.right() - at.x;
            let dot = if tint.is_some() { 18.0 } else { 0.0 };
            let line = start_of_line(painter, given, font, p.ink, room - dot);
            inside.galley(at - vec2(0.0, 7.0 + line.size().y / 2.0), line, p.ink);
            let small = FontId::proportional(11.0);
            let line = end_of_line(painter, &self.file_name, &small, p.muted, room);
            inside.galley(at + vec2(0.0, 9.0 - line.size().y / 2.0), line, p.muted);
        } else if is_file {
            let short = self.file_name.strip_suffix(".honk").unwrap_or(&self.file_name);
            inside.text(at, Align2::LEFT_CENTER, short, font, p.ink);
        } else {
            let (user, host) = self.file_name.split_once('@').unwrap_or(("", &self.file_name));
            let host_line = end_of_line(painter, host, &font, p.ink, clip.right() - at.x);
            let up = if user.is_empty() { 0.0 } else { 7.0 };
            inside.galley(at - vec2(0.0, up + host_line.size().y / 2.0), host_line, p.ink);
            let small = FontId::proportional(11.0);
            inside.text(at + vec2(0.0, 9.0), Align2::LEFT_CENTER, user, small, p.muted);
        }
        let at = pos2(rect.right() - 14.0, y);
        let font = FontId::new(14.0, icons());
        painter.text(at, Align2::CENTER_CENTER, icon::CARET_UP_DOWN, font, p.muted);
        let hint = listed.map_or_else(|| self.file_name.clone(), Listed::hint);
        let response = response.on_hover_text(hint);
        let zone = snapshot.catalog().zone().map_or("", |zone| zone.name());
        let shown = Popup::menu(&response).gap(4.0).show(|ui| {
            ui.set_width(rect.width() - 12.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if !is_file {
                ui.label(format!("Time zone: {zone}"));
            } else if nav(ui, icon::GLOBE, &format!("Time zone: {zone}"), "", false) {
                return Some(Command::Zone);
            }
            nav(ui, icon::SIGN_OUT, "Close database", "", false).then_some(Command::Close)
        });
        shown?.inner
    }
}
