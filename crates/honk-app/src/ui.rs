//! The parts that all views share: cards, buttons, menus and tabs.

use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    Align2, CollapsingHeader, Color32, ComboBox, Context, CornerRadius, FontId, Frame, Galley, Id,
    InnerResponse, Label, Margin, Mesh, Modal, Painter, Popup, Rect, RectAlign, Response, Role,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use egui_phosphor::regular::CARET_DOWN;
use honk_core::Error;

use crate::cloud::is_waiting;
use crate::connections::errors::DETAILS;
use crate::theme::{Palette, fade, glide, icons, medium, palette, shadow};

/// The height of a control.
pub const CONTROL: f32 = 30.0;
/// The radius of a control.
const RADIUS: CornerRadius = CornerRadius::same(8);

/// The icons stand a little low in their font.
const LIFT: Vec2 = vec2(0.0, 0.75);

/// The part of the ink that lies on a thing under the pointer.
pub const HOVER: f32 = 0.05;

/// How much a button wants to be pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The main action of a view. One for each view.
    Main,
    Quiet,
    /// Only text until the pointer is over it.
    Ghost,
    /// A change that is not saved, or that nobody can undo.
    Danger,
}

/// A button. `icon` can be empty. Its name for a screen reader is `text`.
pub fn button(ui: &mut Ui, icon: &str, text: &str, look: Look) -> Response {
    let p = palette(ui);
    let font = FontId::new(13.5, medium());
    let label = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    let icon_width = match (icon.is_empty(), text.is_empty()) {
        (true, _) => 0.0,
        (false, true) => 16.0,
        (false, false) => 23.0,
    };
    let side = if text.is_empty() { 7.0 } else { 12.0 };
    let size = vec2(label.size().x + icon_width + side * 2.0, CONTROL);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let down = if response.is_pointer_button_down_on() { 1.0 } else { 0.0 };
    let rect = rect.shrink(down * 0.8);
    let (fill, ink) = match look {
        Look::Main => (p.press.lerp_to_gamma(Color32::BLACK, hover * 0.1), p.on_color),
        Look::Danger => (p.cooked.lerp_to_gamma(p.ink, hover * 0.12), p.base),
        Look::Quiet => (p.quiet.lerp_to_gamma(p.lit, hover), p.ink),
        Look::Ghost => (p.ink.gamma_multiply(hover * HOVER), p.muted.lerp_to_gamma(p.ink, hover)),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, RADIUS, fill);
    let mut x = rect.left() + side;
    if !icon.is_empty() {
        let at = pos2(x + 8.0, rect.center().y) - LIFT;
        painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(16.0, icons()), ink);
        x += icon_width;
    }
    painter.galley(pos2(x, rect.center().y - label.size().y / 2.0), label, ink);
    if response.has_focus() {
        focus_ring(painter, rect, RADIUS, p);
    }
    response
}

/// A button with only an icon. `name` is the hint and the name for a screen reader.
pub fn icon_button(ui: &mut Ui, icon: &str, name: &str) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(CONTROL), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    ui.painter().rect_filled(rect, RADIUS, p.ink.gamma_multiply(hover * HOVER));
    let ink = p.muted.lerp_to_gamma(p.ink, hover);
    let font = FontId::new(17.0, icons());
    ui.painter().text(rect.center() - LIFT, Align2::CENTER_CENTER, icon, font, ink);
    if response.has_focus() {
        focus_ring(ui.painter(), rect, RADIUS, p);
    }
    response.on_hover_text(name)
}

pub fn focus_ring(painter: &Painter, rect: Rect, radius: CornerRadius, p: &Palette) {
    let ring = Stroke::new(2.0, p.live);
    painter.rect_stroke(rect.expand(2.0), radius, ring, StrokeKind::Outside);
}

/// One of a few large choices, as wide as its place. Its texts take more lines when they are long.
pub fn choice(ui: &mut Ui, icon: &str, name: &str, text: &str, is_selected: bool) -> Response {
    const SIDE: f32 = 12.0;
    const ICON: f32 = 30.0;
    let p = palette(ui);
    let width = ui.available_width();
    let room = width - ICON - 2.0 * SIDE;
    let painter = ui.painter();
    let name_line = painter.layout(name.to_owned(), FontId::new(14.0, medium()), p.ink, room);
    let font = FontId::proportional(13.0);
    let lines = painter.layout(text.to_owned(), font, p.muted, room);
    let height = name_line.size().y + lines.size().y + 2.0 + 2.0 * 9.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), is_selected, name);
        info.current_text_value = Some(text.to_owned());
        info
    });
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, RADIUS, p.quiet.lerp_to_gamma(p.lit, hover));
    if is_selected {
        painter.rect_stroke(rect, RADIUS, Stroke::new(1.5, p.ink), StrokeKind::Inside);
    }
    let at = pos2(rect.left() + SIDE + 9.0, rect.center().y) - LIFT;
    let ink = if is_selected { p.ink } else { p.muted.lerp_to_gamma(p.ink, hover) };
    painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(19.0, icons()), ink);
    let top = rect.top() + 9.0;
    let left = rect.left() + SIDE + ICON;
    let next = top + name_line.size().y + 2.0;
    painter.galley(pos2(left, top), name_line, p.ink);
    painter.galley(pos2(left, next), lines, p.muted);
    if response.has_focus() {
        focus_ring(painter, rect, RADIUS, p);
    }
    response
}

/// Work that goes on, with a text that takes more lines when it is long.
pub fn waiting(ui: &mut Ui, text: &str) {
    ui.horizontal_top(|ui| {
        ui.add(eframe::egui::Spinner::new().size(18.0));
        ui.add(Label::new(text).wrap());
    });
}

/// The frame of a card.
pub fn card_frame(p: &Palette) -> Frame {
    Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.line)).corner_radius(10)
}

/// Shows content on a card.
pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let p = palette(ui);
    card_frame(p).inner_margin(Margin::same(16)).show(ui, content)
}

/// Shows content on a panel that floats over a picture.
pub fn floating<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let p = palette(ui);
    let frame = Frame::new()
        .fill(p.overlay)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(12)
        .shadow(shadow(p, 20))
        .inner_margin(Margin::same(10));
    frame.show(ui, content)
}

/// The commands behind a button. A click on one of them closes the menu.
pub fn menu<R>(button: &Response, content: impl FnOnce(&mut Ui) -> Option<R>) -> Option<R> {
    let shown = Popup::menu(button).align(RectAlign::BOTTOM_END).gap(4.0).show(|ui| {
        ui.set_width(200.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        content(ui)
    });
    shown?.inner
}

/// Hides the hard edge where a scrolled page goes under the controls above it.
pub fn fade_top(ui: &Ui, area: Rect, offset: f32) {
    let color = palette(ui).base;
    let strength = (offset / 24.0).clamp(0.0, 1.0);
    let mut mesh = Mesh::default();
    for (x, y, alpha) in [(0, 0, 1.0), (1, 0, 1.0), (0, 1, 0.0), (1, 1, 0.0)] {
        let at = pos2(
            if x == 0 { area.left() } else { area.right() },
            area.top() + if y == 0 { 0.0 } else { 28.0 },
        );
        mesh.colored_vertex(at, color.gamma_multiply(alpha * strength));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    ui.painter().add(Shape::mesh(mesh));
}

/// Less room than this for a page makes its controls smaller.
pub fn is_narrow(ui: &Ui) -> bool {
    ui.max_rect().width() < 620.0
}

/// A list that opens under its button. The rest of `ComboBox` is as in egui.
pub fn picker(salt: impl Hash + Debug) -> ComboBox<'static> {
    ComboBox::from_id_salt(Id::unique(salt)).icon(|ui, rect, _, _| {
        let font = FontId::new(13.0, icons());
        let ink = palette(ui).muted;
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, CARET_DOWN, font, ink);
    })
}

/// Tabs with a plate that slides to the selected one: value, icon and name. The icon can be empty.
/// Returns `true` after a change.
pub fn tabs<T: PartialEq + Copy>(
    ui: &mut Ui,
    salt: &str,
    options: &[(T, &str, &str)],
    selected: &mut T,
) -> bool {
    const HEIGHT: f32 = 28.0;
    let p = palette(ui);
    let font = FontId::new(13.0, medium());
    let labels: Vec<_> = options
        .iter()
        .map(|(_, _, name)| {
            let label = (*name).to_owned();
            ui.painter().layout_no_wrap(label, font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let before = |icon: &str| if icon.is_empty() { 0.0 } else { 20.0 };
    let widths = options.iter().zip(&labels);
    let widths: Vec<f32> =
        widths.map(|((_, icon, _), label)| label.size().x + before(icon) + 22.0).collect();
    let size = vec2(widths.iter().sum::<f32>() + 4.0, HEIGHT);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = Id::unique(("tabs", salt));
    ui.painter().rect_filled(area, 8.0, p.quiet);

    let mut x = area.left() + 2.0;
    let mut places = Vec::with_capacity(options.len());
    for width in &widths {
        places.push(Rect::from_min_size(pos2(x, area.top() + 2.0), vec2(*width, HEIGHT - 4.0)));
        x += width;
    }
    let plate = CornerRadius::same(6);
    if let Some(i) = options.iter().position(|(value, ..)| value == selected) {
        let left = glide(ui.ctx(), id.with("left"), places[i].left() - area.left());
        let width = glide(ui.ctx(), id.with("width"), places[i].width());
        let pill = Rect::from_min_size(
            pos2(area.left() + left, places[i].top()),
            vec2(width, places[i].height()),
        );
        ui.painter().add(shadow(p, 3).as_shape(pill, plate));
        ui.painter().rect_filled(pill, plate, if p.is_dark { p.lit } else { p.base });
        let edge = Stroke::new(0.5, p.ink.gamma_multiply(0.12));
        ui.painter().rect_stroke(pill, plate, edge, StrokeKind::Outside);
    }
    let mut changed = false;
    for (i, ((value, icon, name), label)) in options.iter().zip(labels).enumerate() {
        let is_selected = value == selected;
        let response = ui.interact(places[i], id.with(i), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_selected, *name));
        let on = fade(ui.ctx(), response.id, is_selected || response.hovered());
        let ink = p.muted.lerp_to_gamma(p.ink, on);
        let (left, y) = (places[i].left() + 11.0, places[i].center().y);
        if !icon.is_empty() {
            let font = FontId::new(14.0, icons());
            ui.painter().text(pos2(left + 7.0, y), Align2::CENTER_CENTER, *icon, font, ink);
        }
        ui.painter().galley(pos2(left + before(icon), y - label.size().y / 2.0), label, ink);
        if response.has_focus() {
            focus_ring(ui.painter(), places[i], plate, p);
        }
        if response.clicked() && !is_selected {
            *selected = *value;
            changed = true;
        }
    }
    changed
}

/// A name with the color of its group. A click can select it.
pub fn chip(ui: &mut Ui, color: Color32, name: &str, on: bool) -> Response {
    let p = palette(ui);
    let font = FontId::proportional(12.5);
    let label = ui.painter().layout_no_wrap(name.to_owned(), font, Color32::PLACEHOLDER);
    let size = vec2(label.size().x + 32.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let hover = fade(ui.ctx(), response.id, response.hovered());
    ui.painter().rect_filled(rect, 13.0, p.ink.gamma_multiply(hover * HOVER));
    let color = if on { color } else { p.muted.gamma_multiply(0.4) };
    ui.painter().circle_filled(pos2(rect.left() + 13.0, rect.center().y), 4.5, color);
    let ink = if on { p.ink } else { p.muted };
    let at = pos2(rect.left() + 23.0, rect.center().y - label.size().y / 2.0);
    ui.painter().galley(at, label, ink);
    response
}

/// One line of the sidebar or of a menu. `icon` can be empty.
pub fn nav(ui: &mut Ui, icon: &str, name: &str, number: &str, selected: bool) -> bool {
    let p = palette(ui);
    let size = vec2(ui.available_width(), CONTROL);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(Role::Button, true, selected, name);
        // A screen reader says the text at the end of the line too.
        info.current_text_value = Some(number.to_owned()).filter(|number| !number.is_empty());
        info
    });
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let on = fade(ui.ctx(), response.id.with("on"), selected);
    let painter = ui.painter();
    let radius = CornerRadius::same(7);
    painter.rect_filled(rect, radius, p.ink.gamma_multiply((HOVER * hover).max(0.075 * on)));
    let ink = p.muted.lerp_to_gamma(p.ink, on.max(hover));
    let y = rect.center().y;
    let mut left = rect.left() + 9.0;
    if !icon.is_empty() {
        let at = pos2(left + 8.0, y) - LIFT;
        painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(16.0, icons()), ink);
        left += 25.0;
    }
    let font = FontId::proportional(12.5);
    let at = pos2(rect.right() - 9.0, y);
    let number = painter.text(at, Align2::RIGHT_CENTER, number, font, p.muted);
    let clip = Rect::from_min_max(rect.min, pos2(number.left() - 6.0, rect.bottom()));
    let font = FontId::new(13.5, medium());
    let at = pos2(left, y);
    let galley = start_of_line(painter, name, font, ink, clip.right() - left);
    let is_cut = galley.elided;
    painter.galley(at - vec2(0.0, galley.size().y / 2.0), galley, ink);
    if response.has_focus() {
        focus_ring(painter, rect, radius, p);
    }
    let is_clicked = response.clicked();
    if is_cut {
        response.on_hover_text(name);
    }
    is_clicked
}

/// The start of a text that is too long for its room.
pub fn start_of_line(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    room: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(room.max(0.0));
    painter.layout_job(job)
}

/// The end of a text that is too long for its room. The end of an address says whose computer it is, so the
/// start goes away.
pub fn end_of_line(
    painter: &Painter,
    text: &str,
    font: &FontId,
    color: Color32,
    room: f32,
) -> Arc<Galley> {
    let mut rest = text;
    loop {
        let sign = if rest.len() < text.len() { "…" } else { "" };
        let line = painter.layout_no_wrap(format!("{sign}{rest}"), font.clone(), color);
        let mut signs = rest.chars();
        signs.next();
        if line.size().x <= room || signs.as_str().is_empty() {
            return line;
        }
        rest = signs.as_str();
    }
}

/// Both ends of a computer's name that is too long for its room: the start says which computer it is, and the longer end
/// says whose.
pub fn ends_of_line(
    painter: &Painter,
    text: &str,
    font: &FontId,
    color: Color32,
    room: f32,
) -> Arc<Galley> {
    let signs: Vec<char> = text.chars().collect();
    let mut kept = signs.len();
    loop {
        let start = kept / 3;
        let line: String = match kept == signs.len() {
            true => text.to_owned(),
            false => {
                let end = &signs[signs.len() - (kept - start)..];
                signs[..start].iter().chain(&['…']).chain(end).collect()
            }
        };
        let line = painter.layout_no_wrap(line, font.clone(), color);
        if line.size().x <= room || kept <= 1 {
            return line;
        }
        kept -= 1;
    }
}

/// The name of a view.
pub fn heading(ui: &mut Ui, text: &str) {
    ui.add(Label::new(crate::theme::title(text, 17.0)).truncate());
}

/// A small name over a group of things.
pub fn caption(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    let text = eframe::egui::RichText::new(text).font(FontId::new(12.5, medium())).color(p.muted);
    ui.label(text);
}

/// An icon in a text line. A text without this font has other letters in its place.
pub fn sign(ui: &mut Ui, icon: &str, size: f32, ink: Color32) {
    let text = eframe::egui::RichText::new(icon).font(FontId::new(size, icons()));
    ui.label(text.color(ink));
}

/// An error. The sign shows it to a person who cannot see the color. The text of a program is closed under its words.
pub fn problem(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    let (text, details) = text.split_once(DETAILS).unwrap_or((text, ""));
    ui.horizontal_top(|ui| {
        let sign = eframe::egui::RichText::new(egui_phosphor::regular::WARNING);
        ui.label(sign.font(FontId::new(16.0, icons())).color(p.cooked));
        ui.add(Label::new(eframe::egui::RichText::new(text).color(p.cooked)).wrap());
    });
    if !details.is_empty() {
        CollapsingHeader::new("Details").show_unindented(ui, |ui| {
            ui.add(Label::new(eframe::egui::RichText::new(details).color(p.muted)).wrap());
        });
    }
}

/// Why there is no data yet. An answer that is on its way from another computer is not a problem.
pub fn no_data(ui: &mut Ui, error: &Error) {
    if is_waiting(error) {
        ui.spinner();
    } else {
        problem(ui, &error.to_string());
    }
}

/// A dialog in the middle of the window.
pub fn dialog(ctx: &Context, name: &str) -> Modal {
    let frame = Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(24);
    Modal::new(Id::unique(name)).frame(frame)
}
