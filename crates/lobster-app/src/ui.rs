//! The parts that all views share: cards, buttons, tabs and the light in the background.

use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Id, InnerResponse, Margin, Mesh, Painter, Pos2,
    Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
    epaint::RectShape, pos2, vec2,
};

use crate::theme::{Palette, fade, glide, icons, medium, palette, shadow, strong};

/// The height of a control.
pub const CONTROL: f32 = 32.0;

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
    let side = if text.is_empty() { 8.0 } else { 13.0 };
    let size = vec2(label.size().x + icon_width + side * 2.0, CONTROL);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let down = if response.is_pointer_button_down_on() { 1.0 } else { 0.0 };
    let rect = rect.shrink(down * 0.8);
    let (fill, ink, edge) = match look {
        Look::Main => (p.press.lerp_to_gamma(p.live, hover * 0.5), p.on_color, None),
        Look::Danger => {
            let ink = if p.is_dark { p.base } else { p.on_color };
            (p.cooked.lerp_to_gamma(p.ink, hover * 0.12), ink, None)
        }
        Look::Quiet => {
            let quiet = ui.visuals().widgets.inactive.bg_fill;
            (quiet.lerp_to_gamma(p.live, hover * 0.14), p.ink, Some(p.line))
        }
        Look::Ghost => {
            (p.live.gamma_multiply(hover * 0.12), p.muted.lerp_to_gamma(p.ink, hover), None)
        }
    };
    let radius = CornerRadius::same(9);
    if matches!(look, Look::Main | Look::Danger) && ui.is_enabled() {
        // The light under the button gets stronger when the pointer comes.
        let glow = RectShape::filled(
            rect.translate(vec2(0.0, 3.0)).expand(1.0),
            radius,
            fill.gamma_multiply(0.22 + 0.25 * hover),
        );
        ui.painter().add(glow.with_blur_width(16.0));
    }
    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    if let Some(edge) = edge {
        let edge = edge.lerp_to_gamma(p.live, hover * 0.7);
        painter.rect_stroke(rect, radius, Stroke::new(1.0, edge), StrokeKind::Inside);
    } else if look != Look::Ghost {
        light_edge(painter, rect, 9.0, 0.22);
    }
    let mut x = rect.left() + side;
    if !icon.is_empty() {
        let at = pos2(x + 8.0, rect.center().y);
        painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(16.0, icons()), ink);
        x += icon_width;
    }
    painter.galley(pos2(x, rect.center().y - label.size().y / 2.0), label, ink);
    if response.has_focus() {
        focus_ring(painter, rect, radius, p);
    }
    response
}

/// A button with only an icon. `name` is the hint and the name for a screen reader.
pub fn icon_button(ui: &mut Ui, icon: &str, name: &str) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(CONTROL), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    ui.painter().rect_filled(rect, 9.0, p.live.gamma_multiply(hover * 0.14));
    let ink = p.muted.lerp_to_gamma(p.ink, hover);
    let font = FontId::new(17.0, icons());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, font, ink);
    if response.has_focus() {
        focus_ring(ui.painter(), rect, CornerRadius::same(9), p);
    }
    response.on_hover_text(name)
}

fn focus_ring(painter: &Painter, rect: Rect, radius: CornerRadius, p: &Palette) {
    let ring = Stroke::new(2.0, p.live);
    painter.rect_stroke(rect.expand(2.0), radius, ring, StrokeKind::Outside);
}

/// A thin light on the top edge, as if the light came from above.
fn light_edge(painter: &Painter, rect: Rect, radius: f32, strength: f32) {
    let y = rect.top() + 0.5;
    let white = Color32::WHITE.gamma_multiply(strength);
    let (left, right) = (rect.left() + radius, rect.right() - radius);
    let middle = rect.center().x;
    let mut mesh = Mesh::default();
    for (x, color) in [(left, Color32::TRANSPARENT), (middle, white), (right, Color32::TRANSPARENT)]
    {
        mesh.colored_vertex(pos2(x, y), color);
        mesh.colored_vertex(pos2(x, y + 1.0), color);
    }
    for i in [0, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 2, i + 3);
    }
    painter.add(Shape::mesh(mesh));
}

/// The frame of a card.
pub fn card_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(14)
        .shadow(shadow(p, if p.is_dark { 20 } else { 14 }))
}

/// Shows content on a card.
pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let p = palette(ui);
    let shown = card_frame(p).inner_margin(Margin::same(18)).show(ui, content);
    if p.is_dark {
        light_edge(ui.painter(), shown.response.rect, 14.0, 0.16);
    }
    shown
}

/// Shows content on a panel that floats over a picture.
pub fn floating<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let p = palette(ui);
    let frame = Frame::new()
        .fill(p.overlay.gamma_multiply(if p.is_dark { 0.86 } else { 0.94 }))
        .stroke(Stroke::new(1.0, p.line.lerp_to_gamma(p.live, 0.12)))
        .corner_radius(16)
        .shadow(shadow(p, 32))
        .inner_margin(Margin::same(10));
    let shown = frame.show(ui, content);
    if p.is_dark {
        light_edge(ui.painter(), shown.response.rect, 16.0, 0.2);
    }
    shown
}

/// Tabs with a light that slides to the selected one. Returns `true` after a change.
pub fn tabs<T: PartialEq + Copy>(
    ui: &mut Ui,
    salt: &str,
    options: &[(T, &str, &str)],
    selected: &mut T,
) -> bool {
    let p = palette(ui);
    let font = FontId::new(13.0, medium());
    let labels: Vec<_> = options
        .iter()
        .map(|(_, _, name)| {
            let label = (*name).to_owned();
            ui.painter().layout_no_wrap(label, font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let widths: Vec<f32> = labels.iter().map(|label| label.size().x + 46.0).collect();
    let size = vec2(widths.iter().sum::<f32>() + 6.0, CONTROL + 4.0);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = Id::unique(("tabs", salt));
    ui.painter().rect_filled(area, 11.0, ui.visuals().extreme_bg_color);
    let edge = Stroke::new(1.0, p.line);
    ui.painter().rect_stroke(area, 11.0, edge, StrokeKind::Inside);

    let mut x = area.left() + 3.0;
    let mut places = Vec::with_capacity(options.len());
    for width in &widths {
        places.push(Rect::from_min_size(pos2(x, area.top() + 3.0), vec2(*width, CONTROL - 2.0)));
        x += width;
    }
    if let Some(i) = options.iter().position(|(value, ..)| value == selected) {
        let left = glide(ui.ctx(), id.with("left"), places[i].left() - area.left());
        let width = glide(ui.ctx(), id.with("width"), places[i].width());
        let pill = Rect::from_min_size(
            pos2(area.left() + left, places[i].top()),
            vec2(width, places[i].height()),
        );
        let fill = if p.is_dark { p.live.gamma_multiply(0.2) } else { p.raised };
        ui.painter().add(shadow(p, 10).as_shape(pill, 9.0));
        ui.painter().rect_filled(pill, 9.0, fill);
        let edge = Stroke::new(1.0, p.live.gamma_multiply(0.45));
        ui.painter().rect_stroke(pill, 9.0, edge, StrokeKind::Inside);
    }
    let mut changed = false;
    for (i, ((value, icon, name), label)) in options.iter().zip(labels).enumerate() {
        let is_selected = value == selected;
        let response = ui.interact(places[i], id.with(i), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_selected, *name));
        let on = fade(ui.ctx(), response.id, is_selected || response.hovered());
        let ink = p.muted.lerp_to_gamma(p.ink, on);
        let y = places[i].center().y;
        let icon_font = FontId::new(15.0, icons());
        let at = pos2(places[i].left() + 20.0, y);
        ui.painter().text(at, Align2::CENTER_CENTER, *icon, icon_font, ink);
        let at = pos2(places[i].left() + 33.0, y - label.size().y / 2.0);
        ui.painter().galley(at, label, ink);
        if response.has_focus() {
            focus_ring(ui.painter(), places[i], CornerRadius::same(9), p);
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
    ui.painter().rect_filled(rect, 13.0, p.live.gamma_multiply(hover * 0.14));
    let color = if on { color } else { p.muted.gamma_multiply(0.4) };
    ui.painter().circle_filled(pos2(rect.left() + 13.0, rect.center().y), 4.5, color);
    let ink = if on { p.ink } else { p.muted };
    let at = pos2(rect.left() + 23.0, rect.center().y - label.size().y / 2.0);
    ui.painter().galley(at, label, ink);
    response
}

/// One line of the sidebar. `share` draws the size of a collection as a line under its name.
pub fn nav(ui: &mut Ui, icon: &str, name: &str, number: &str, share: f32, selected: bool) -> bool {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
    let hover = fade(ui.ctx(), response.id, response.hovered() || response.has_focus());
    let on = fade(ui.ctx(), response.id.with("on"), selected);
    let painter = ui.painter();
    painter.rect_filled(rect, 9.0, p.live.gamma_multiply(0.08 * hover + 0.14 * on));
    if on > 0.01 {
        let height = 18.0 * on;
        let mark = Rect::from_center_size(rect.left_center() + vec2(1.5, 0.0), vec2(3.0, height));
        let glow = RectShape::filled(mark.expand(2.0), 4.0, p.live.gamma_multiply(0.5 * on));
        painter.add(glow.with_blur_width(10.0));
        painter.rect_filled(mark, 2.0, p.live);
    }
    let ink = p.muted.lerp_to_gamma(p.ink, on.max(hover));
    let y = rect.center().y;
    let icon_ink = p.muted.lerp_to_gamma(p.live, on);
    let at = pos2(rect.left() + 21.0, y);
    painter.text(at, Align2::CENTER_CENTER, icon, FontId::new(16.0, icons()), icon_ink);
    let at = pos2(rect.left() + 38.0, y);
    let clip = Rect::from_min_max(rect.min, pos2(rect.right() - 62.0, rect.bottom()));
    let font = FontId::new(13.5, medium());
    let place = painter.with_clip_rect(clip).text(at, Align2::LEFT_CENTER, name, font, ink);
    if share > 0.0 {
        let full = rect.right() - 12.0 - (rect.left() + 38.0);
        let y = rect.bottom() - 4.0;
        let from = pos2(place.left(), y);
        let line = Stroke::new(1.5, p.live.gamma_multiply(0.25 + 0.35 * on));
        painter.line_segment([from, from + vec2((full * share).max(2.0), 0.0)], line);
    }
    let at = pos2(rect.right() - 12.0, y);
    painter.text(at, Align2::RIGHT_CENTER, number, FontId::proportional(11.5), p.muted);
    if response.has_focus() {
        focus_ring(painter, rect, CornerRadius::same(9), p);
    }
    response.clicked()
}

/// The deep sea: a dark plane with light from two sides.
pub fn backdrop(ui: &Ui, rect: Rect) {
    let p = palette(ui);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, p.base);
    let strength = if p.is_dark { 0.55 } else { 0.75 };
    let size = rect.width().max(rect.height());
    let places = [
        rect.left_top() + vec2(size * 0.16, -size * 0.12),
        rect.right_bottom() + vec2(-size * 0.05, size * 0.18),
    ];
    for (at, color) in places.into_iter().zip(p.lights) {
        painter.add(light(at, size * 0.62, color.gamma_multiply(strength)));
    }
}

/// A round light that gets weaker to its edge.
pub fn light(at: Pos2, radius: f32, color: Color32) -> Shape {
    const SIDES: u32 = 48;
    /// The distance and the strength. More rings give a softer edge.
    const RINGS: [(f32, f32); 5] =
        [(0.25, 0.82), (0.45, 0.5), (0.65, 0.22), (0.85, 0.05), (1.0, 0.0)];
    let mut mesh = Mesh::default();
    mesh.colored_vertex(at, color);
    for (distance, strength) in RINGS {
        for side in 0..SIDES {
            let angle = std::f32::consts::TAU * side as f32 / SIDES as f32;
            let place = at + Vec2::angled(angle) * radius * distance;
            mesh.colored_vertex(place, color.gamma_multiply(strength));
        }
    }
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        mesh.add_triangle(0, 1 + side, 1 + next);
        for ring in 1..RINGS.len() as u32 {
            let (inner, outer) = (1 + (ring - 1) * SIDES, 1 + ring * SIDES);
            mesh.add_triangle(inner + side, outer + side, outer + next);
            mesh.add_triangle(inner + side, outer + next, inner + next);
        }
    }
    Shape::mesh(mesh)
}

/// The name of a view.
pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(crate::theme::title(text, 26.0));
}

/// A small name over a group of things.
pub fn caption(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    let text = eframe::egui::RichText::new(text).font(FontId::new(12.0, strong())).color(p.muted);
    ui.label(text);
}
