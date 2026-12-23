//! A query as the plates of a lobster tail: each stage overlaps the next one.
//!
//! A plate shows its stage and the number of rows that leave it. A click shows these rows.

use eframe::egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
};

use crate::grid::with_separators;
use crate::theme::{palette, strong};

/// One stage of a query.
pub struct Plate {
    pub text: String,
    /// The rows after the stage, when they are known.
    pub rows: Option<u64>,
}

const CURVE: f32 = 16.0;
const HEIGHT: f32 = 58.0;
const MAX_TEXT: usize = 34;

/// Draws the plates in lines. Returns the plate that was clicked.
pub fn show(ui: &mut Ui, plates: &[Plate], selected: Option<usize>) -> Option<usize> {
    let p = palette(ui);
    let font = FontId::new(14.0, strong());
    let small = FontId::proportional(12.0);
    let mut placed = Vec::with_capacity(plates.len());
    let (mut x, mut y) = (0.0, 0.0);
    for plate in plates {
        let text = shorten(&plate.text);
        let galley = ui.painter().layout_no_wrap(text, font.clone(), Color32::PLACEHOLDER);
        let width = galley.size().x.max(64.0) + 34.0;
        if x > 0.0 && x + width + CURVE > ui.available_width() {
            x = 0.0;
            y += HEIGHT + 10.0;
        }
        placed.push((Rect::from_min_size(pos2(x, y), Vec2::new(width, HEIGHT)), galley));
        x += width;
    }
    let size = Vec2::new(ui.available_width(), y + HEIGHT);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());

    let mut clicked = None;
    // The last plate comes first, so that each plate covers the start of the next one.
    for (i, (rect, galley)) in placed.into_iter().enumerate().rev() {
        let rect = rect.translate(area.min.to_vec2());
        let response = ui.interact(rect, ui.scope_id().with(("plate", i)), Sense::click());
        response.widget_info(|| {
            eframe::egui::WidgetInfo::labeled(
                eframe::egui::Role::Button,
                true,
                format!("Rows after: {}", plates[i].text),
            )
        });
        if response.clicked() {
            clicked = Some(i);
        }
        let is_selected = selected == Some(i);
        let tint = 0.12 + 0.05 * (i % 2) as f32 + if response.hovered() { 0.08 } else { 0.0 };
        let fill = if is_selected { p.live } else { mix(p.surface, p.live, tint) };
        let ink = if is_selected { p.on_color } else { p.ink };
        let border = Stroke::new(1.5, p.surface);
        ui.painter().add(Shape::convex_polygon(outline(rect), fill, border));
        if response.has_focus() {
            let radius = CornerRadius::same(4);
            let ring = Stroke::new(2.0, p.live);
            ui.painter().rect_stroke(rect.shrink(3.0), radius, ring, StrokeKind::Inside);
        }
        // The previous plate covers the start.
        let left = rect.left() + if i == 0 { 14.0 } else { CURVE + 8.0 };
        ui.painter().galley(pos2(left, rect.top() + 10.0), galley, ink);
        if let Some(rows) = plates[i].rows {
            let unit = if rows == 1 { "row" } else { "rows" };
            let text = format!("{} {unit}", with_separators(&rows.to_string()));
            let ink = if is_selected { p.on_color } else { p.muted };
            let at = pos2(left, rect.top() + 32.0);
            ui.painter().text(at, eframe::egui::Align2::LEFT_TOP, text, small.clone(), ink);
        }
        response.on_hover_text(&plates[i].text);
    }
    clicked
}

/// A box with a curved right side that goes over the next plate.
fn outline(rect: Rect) -> Vec<Pos2> {
    const STEPS: usize = 14;
    let mut points = vec![rect.left_bottom(), rect.left_top()];
    for step in 0..=STEPS {
        let angle = std::f32::consts::PI * (step as f32 / STEPS as f32 - 0.5);
        let x = rect.right() + CURVE * angle.cos();
        points.push(pos2(x, rect.center().y + rect.height() / 2.0 * angle.sin()));
    }
    points
}

fn mix(a: Color32, b: Color32, amount: f32) -> Color32 {
    a.lerp_to_gamma(b, amount)
}

fn shorten(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_TEXT {
        return line;
    }
    line.chars().take(MAX_TEXT - 1).chain(['…']).collect()
}
