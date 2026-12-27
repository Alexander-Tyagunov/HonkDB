//! The left side of the window: the database, the views and the collections.

use std::ops::Range;

use eframe::egui::{
    Align, Align2, FontId, Frame, Layout, Margin, Panel, Popup, Role, ScrollArea, Sense, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;

use super::{View, Workspace};
use crate::app::Action;
use crate::command::Command;
use crate::data::Snapshot;
use crate::grid::with_separators;
use crate::help;
use crate::live;
use crate::mascot;
use crate::theme::{icons, palette, strong};
use crate::ui::{CONTROL, HOVER, Look, button, caption, icon_button, nav};

const ICON: f32 = 22.0;
/// With more collections, the window builds only the ones on the screen. With fewer, a person can go through
/// all of them with the Tab key.
const MANY: usize = 500;

impl Workspace {
    pub(super) fn show_sidebar(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        actions: &mut Vec<Action>,
    ) {
        // The buttons of the window are at the top left on macOS.
        let top = if cfg!(target_os = "macos") { 46 } else { 14 };
        let margin = Margin { left: 10, right: 10, top, bottom: 12 };
        let panel = Panel::left("collections").default_size(220.0).size_range(190.0..=360.0);
        let panel = panel.show_separator_line(false).frame(Frame::new().inner_margin(margin));
        panel.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(command) = self.show_database(ui, snapshot) {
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
            let is_history = self.view == View::History;
            if nav(ui, icon::CLOCK_COUNTER_CLOCKWISE, "History", "", is_history) {
                self.view = View::History;
            }
            if live::can_be(&self.db)
                && nav(ui, icon::BROADCAST, "Live views", "", self.view == View::LiveViews)
            {
                self.open_live();
            }
            // Other programs change this database, and the app does not see it.
            if !is_file && nav(ui, icon::ARROWS_CLOCKWISE, "Refresh", "", false) {
                actions.push(Action::Reload);
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.add_space(9.0);
                caption(ui, "Collections");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if is_file && icon_button(ui, icon::PLUS, "New collection").clicked() {
                        self.new_collection.get_or_insert_default();
                    }
                });
            });
            let is_old = self.db.file().is_some_and(lobster_core::Database::is_old_format);
            let height = (ui.available_height() - if is_old { 108.0 } else { 70.0 }).max(60.0);
            let area = ScrollArea::vertical().max_height(height).auto_shrink([false, false]);
            let count = snapshot.catalog().collections.len();
            if count > MANY {
                area.show_rows(ui, CONTROL, count, |ui, rows| {
                    self.show_collections(ui, snapshot, rows);
                });
            } else {
                area.show(ui, |ui| self.show_collections(ui, snapshot, 0..count));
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

    /// The name of the file or of the other computer, and the menu for the whole database behind it.
    fn show_database(&self, ui: &mut Ui, snapshot: &Snapshot) -> Option<Command> {
        let p = palette(ui);
        let size = vec2(ui.available_width(), 36.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let name = format!("Database {}", self.file_name);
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
        let at = pos2(rect.left() + ICON + 18.0, y);
        let font = FontId::new(14.0, strong());
        let painter = ui.painter();
        let inside = painter.with_clip_rect(clip);
        if is_file {
            let short = self.file_name.strip_suffix(".lobster").unwrap_or(&self.file_name);
            inside.text(at, Align2::LEFT_CENTER, short, font, p.ink);
        } else {
            // The end of an address says whose computer it is, so the start goes away.
            let (user, host) = self.file_name.split_once('@').unwrap_or(("", &self.file_name));
            let line = |mut text: &str, font: FontId, color| loop {
                let sign = if text.len() < host.len() { "…" } else { "" };
                let line = painter.layout_no_wrap(format!("{sign}{text}"), font.clone(), color);
                if line.size().x <= clip.right() - at.x || text.len() < 2 {
                    break line;
                }
                text = &text[1..];
            };
            let host_line = line(host, font, p.ink);
            let up = if user.is_empty() { 0.0 } else { 7.0 };
            inside.galley(at - vec2(0.0, up + host_line.size().y / 2.0), host_line, p.ink);
            let small = FontId::proportional(11.0);
            inside.text(at + vec2(0.0, 9.0), Align2::LEFT_CENTER, user, small, p.muted);
        }
        let at = pos2(rect.right() - 14.0, y);
        let font = FontId::new(14.0, icons());
        painter.text(at, Align2::CENTER_CENTER, icon::CARET_UP_DOWN, font, p.muted);
        let response = response.on_hover_text(&self.file_name);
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

    fn show_collections(&mut self, ui: &mut Ui, snapshot: &Snapshot, rows: Range<usize>) {
        for collection in &snapshot.catalog().collections[rows] {
            let count = snapshot.count(collection).ok();
            let shown = self.records.as_ref().map(|r| r.collection.as_str());
            let selected = shown == Some(collection.name.as_str()) && self.view.is_collection();
            let number = count.map(|n| with_separators(&n.to_string())).unwrap_or_default();
            if nav(ui, "", &collection.name, &number, selected) {
                self.select(collection.name.clone());
                if !self.view.is_collection() {
                    self.view = View::Records;
                }
            }
        }
    }
}
