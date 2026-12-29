//! The databases of the app with their collections, on the left side of the window.

use std::ops::Range;

use eframe::egui::{
    Align, Align2, FontId, Frame, Layout, Margin, Panel, Rect, Role, ScrollArea, Sense, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use honk_connections::Origin;

use crate::data::Snapshot;
use crate::grid::with_separators;
use crate::label::{Colored, Label};
use crate::theme::{fade, icons, medium, palette};
use crate::ui::{
    CONTROL, HOVER, caption, ends_of_line, focus_ring, icon_button, menu, nav, start_of_line,
};

/// With more lines, the window builds only the ones on the screen. With fewer, a person can go through
/// all of them with the Tab key.
const MANY: usize = 500;
/// The radius of the dot with the color of a database.
pub const DOT: f32 = 4.5;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Only its place is known.
    Closed,
    /// It opens, or it asks for a password or a token.
    Opening,
    Open,
    /// The Web view has it.
    WebView,
}

/// One database.
pub struct Listed {
    /// No other database of this window has or gets this number.
    pub key: u64,
    pub name: String,
    /// What the person gave. `name` has its name too.
    pub label: Label,
    /// The complete path or address.
    pub place: String,
    /// Where it is. The way of the connection says it, and not the person.
    pub origin: Origin,
    pub is_cloud: bool,
    /// The person gave its address, so it is not from the key ring.
    pub can_edit: bool,
    pub state: State,
    pub is_expanded: bool,
    /// The collections of an open database that the window does not show. The view of the shown one has its own.
    pub snapshot: Option<Snapshot>,
}

pub struct Tree {
    pub all: Vec<Listed>,
    pub shown: Option<usize>,
}

/// What the window shows.
pub struct Shown<'a> {
    pub snapshot: &'a Snapshot,
    pub collection: Option<&'a str>,
}

/// What the person selected. The numbers are the keys of the databases, and not their places in the list: a place
/// can belong to another database after a change of the list.
pub enum Pick {
    /// Shows a database, and opens it when it is closed.
    Show(u64),
    /// Shows or hides its collections.
    Expand(u64),
    Collection(u64, String),
    NewCollection,
    Close(u64),
    /// Asks for another name and color.
    Label(u64),
    /// Shows a connection in its form.
    Edit(u64),
    /// Takes it from the list. The database stays.
    Forget(u64),
    /// Shows the page that opens and creates databases.
    Add,
}

#[derive(Clone, Copy)]
enum Line {
    Database(usize),
    Collection(usize, usize),
}

/// The left side of the window.
pub fn sidebar<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    // The buttons of the window are at the top left on macOS.
    let top = if cfg!(target_os = "macos") { 46 } else { 14 };
    let margin = Margin { left: 10, right: 10, top, bottom: 12 };
    let panel = Panel::left("collections").default_size(250.0).size_range(190.0..=360.0);
    let panel = panel.show_separator_line(false).frame(Frame::new().inner_margin(margin));
    let shown = panel.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        content(ui)
    });
    shown.inner
}

impl Listed {
    /// The name for a screen reader, with the color.
    fn spoken(&self) -> String {
        match self.label.color {
            Some(tint) => format!("{}, {}", self.name, tint.name().to_lowercase()),
            None => self.name.clone(),
        }
    }

    /// The place, and the words for where it is and for the color.
    pub fn hint(&self) -> String {
        let place = format!("{}\nWhere: {}", self.place, self.origin.name());
        match self.label.color {
            Some(tint) => format!("{place}\nColor: {}", tint.name().to_lowercase()),
            None => place,
        }
    }
}

impl Tree {
    /// The database that the window shows.
    pub fn current(&self) -> Option<&Listed> {
        self.all.get(self.shown?)
    }

    pub fn is_shown(&self, key: u64) -> bool {
        self.shown.is_some_and(|at| self.all[at].key == key)
    }

    /// `below` is the room for the content under the tree.
    pub fn show(&self, ui: &mut Ui, below: f32, shown: Option<&Shown<'_>>) -> Option<Pick> {
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.add_space(9.0);
            caption(ui, "Databases");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icon::PLUS, "Add a database").clicked() {
                    pick = Some(Pick::Add);
                }
            });
        });
        let mut lines = Vec::new();
        for (at, database) in self.all.iter().enumerate() {
            lines.push(Line::Database(at));
            if let Some(snapshot) = self.snapshot(at, shown).filter(|_| database.is_expanded) {
                let count = snapshot.catalog().collections.len();
                lines.extend((0..count).map(|collection| Line::Collection(at, collection)));
            }
        }
        let height = (ui.available_height() - below).max(60.0);
        let area = ScrollArea::vertical().max_height(height).auto_shrink([false, false]);
        let mut show = |ui: &mut Ui, range: Range<usize>| {
            for line in &lines[range] {
                let picked = match *line {
                    Line::Database(at) => self.show_database(ui, at),
                    Line::Collection(at, collection) => {
                        self.show_collection(ui, at, collection, shown)
                    }
                };
                pick = picked.or(pick.take());
            }
        };
        if lines.len() > MANY {
            area.show_rows(ui, CONTROL, lines.len(), show);
        } else {
            area.show(ui, |ui| show(ui, 0..lines.len()));
        }
        pick
    }

    fn snapshot<'a>(&'a self, at: usize, shown: Option<&Shown<'a>>) -> Option<&'a Snapshot> {
        let own = shown.filter(|_| self.shown == Some(at)).map(|shown| shown.snapshot);
        own.or(self.all[at].snapshot.as_ref())
    }

    fn show_database(&self, ui: &mut Ui, at: usize) -> Option<Pick> {
        let p = palette(ui);
        let database = &self.all[at];
        let is_shown = self.shown == Some(at);
        let is_open = database.state == State::Open;
        let size = vec2(ui.available_width(), CONTROL);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let name = &database.name;
        response
            .widget_info(|| WidgetInfo::selected(Role::Button, true, is_shown, database.spoken()));
        let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
        let ink = if is_shown { p.ink } else { p.muted.lerp_to_gamma(p.ink, hover) };
        let y = rect.center().y;
        let painter = ui.painter();
        painter.rect_filled(rect, 7.0, p.ink.gamma_multiply(HOVER * hover));
        if is_open {
            let caret = if database.is_expanded { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            let font = FontId::new(11.0, icons());
            painter.text(pos2(rect.left() + 8.0, y), Align2::CENTER_CENTER, caret, font, p.muted);
        }
        let (sign, color) = match database.state {
            State::WebView => (icon::BROWSER, p.live),
            // A person sees at any time that this is not a file here.
            _ if database.is_cloud => (icon::CLOUD, if is_open { p.live } else { p.muted }),
            _ => (icon::DATABASE, if is_open { p.ink } else { p.muted }),
        };
        let font = FontId::new(16.0, icons());
        painter.text(pos2(rect.left() + 25.0, y), Align2::CENTER_CENTER, sign, font, color);
        let mut buttons = rect;
        let can_add = is_shown && is_open && !database.is_cloud;
        buttons.min.x = rect.right() - CONTROL * if can_add { 2.0 } else { 1.0 };
        let left = rect.left() + 40.0;
        let mut room = Rect::from_min_max(pos2(left, rect.top()), buttons.left_bottom());
        if let Some(tint) = database.label.color {
            room.max.x -= 16.0;
            painter.circle_filled(pos2(room.right() + 8.0, y), DOT, tint.color(p));
        }
        let origin = database.origin.name();
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(origin));
        let font = FontId::proportional(11.0);
        let origin =
            painter.text(pos2(room.right() - 2.0, y), Align2::RIGHT_CENTER, origin, font, p.muted);
        room.max.x = origin.left() - 6.0;
        let font = FontId::new(13.5, medium());
        let painter = painter.with_clip_rect(room);
        if !database.label.name.is_empty() {
            let line = start_of_line(&painter, name, font, ink, room.width());
            painter.galley(pos2(left, y - line.size().y / 2.0), line, ink);
        } else if database.is_cloud {
            // The computer is the part that a person looks for. The hint has the user too.
            let computer = name.rsplit('@').next().unwrap_or(name);
            let line = ends_of_line(&painter, computer, &font, ink, room.width());
            painter.galley(pos2(left, y - line.size().y / 2.0), line, ink);
        } else {
            painter.text(pos2(left, y), Align2::LEFT_CENTER, name, font, ink);
        }
        if response.has_focus() {
            focus_ring(ui.painter(), rect, 7.into(), p);
        }
        let mut pick = response.clicked().then_some(if is_shown && is_open {
            Pick::Expand(database.key)
        } else {
            Pick::Show(database.key)
        });
        response.on_hover_text(database.hint());
        let layout = Layout::right_to_left(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(buttons).layout(layout), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let more = icon_button(ui, icon::DOTS_THREE, &format!("More for {name}"));
            pick = menu(&more, |ui| self.show_menu(ui, at)).or(pick.take());
            if can_add && icon_button(ui, icon::PLUS, "New collection").clicked() {
                pick = Some(Pick::NewCollection);
            }
        });
        pick
    }

    fn show_menu(&self, ui: &mut Ui, at: usize) -> Option<Pick> {
        let database = &self.all[at];
        let mut pick = None;
        match database.state {
            State::Open => {
                let (sign, text) = if database.is_expanded {
                    (icon::CARET_UP, "Hide the collections")
                } else {
                    (icon::CARET_DOWN, "Show the collections")
                };
                if nav(ui, sign, text, "", false) {
                    pick = Some(Pick::Expand(database.key));
                }
                if nav(ui, icon::SIGN_OUT, "Close it", "", false) {
                    pick = Some(Pick::Close(database.key));
                }
            }
            State::Closed => {
                if nav(ui, icon::FOLDER_OPEN, "Open it", "", false) {
                    pick = Some(Pick::Show(database.key));
                }
            }
            State::Opening => {}
            State::WebView => {
                ui.label("Stop the Web view first.");
                return nav(ui, icon::TAG, "Name and color", "", false)
                    .then_some(Pick::Label(database.key));
            }
        }
        if database.can_edit && nav(ui, icon::PENCIL_SIMPLE, "Edit connection", "", false) {
            pick = Some(Pick::Edit(database.key));
        }
        if nav(ui, icon::TAG, "Name and color", "", false) {
            pick = Some(Pick::Label(database.key));
        }
        if nav(ui, icon::X, "Remove from the list", "", false) {
            pick = Some(Pick::Forget(database.key));
        }
        ui.label(crate::theme::note("The database itself stays.", palette(ui)));
        pick
    }

    fn show_collection(
        &self,
        ui: &mut Ui,
        at: usize,
        collection: usize,
        shown: Option<&Shown<'_>>,
    ) -> Option<Pick> {
        let shown = shown.filter(|_| self.shown == Some(at));
        let snapshot = shown.map(|shown| shown.snapshot).or(self.all[at].snapshot.as_ref())?;
        let collection = &snapshot.catalog().collections[collection];
        // A count from another computer comes only into the window that is shown.
        let has_count = shown.is_some() || snapshot.file().is_some();
        let count = has_count.then(|| snapshot.count(collection).ok()).flatten();
        let number = count.map(|n| with_separators(&n.to_string())).unwrap_or_default();
        let is_selected =
            shown.is_some_and(|shown| shown.collection == Some(collection.name.as_str()));
        let mut rect = ui.available_rect_before_wrap();
        rect.min.x += 31.0;
        rect.max.y = rect.min.y + CONTROL;
        let line = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            nav(ui, "", &collection.name, &number, is_selected)
        });
        line.inner.then(|| Pick::Collection(self.all[at].key, collection.name.clone()))
    }
}
