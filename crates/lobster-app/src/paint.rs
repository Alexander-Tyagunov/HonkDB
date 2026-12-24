//! Paints a plot of `lobster-plot` with the colors of the theme, and shows its numbers at the pointer.
//!
//! `lobster-plot` gives each mark its place. An SVG file uses the same places.

use eframe::egui::{
    Align2, Color32, FontId, Id, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use lobster_core::Type;
use lobster_plot::{
    Align, Amount, Area, Bars, Kind, Mark, Paint, Place, Point, Shape as Plot, Slice, Spot,
    picture, scale,
};

use crate::theme::{Palette, appear, display, note, palette, title};

/// The part of a font below its base line.
const BELOW: f32 = 0.24;
/// The straight sides that a full circle gets.
const SIDES: f64 = 180.0;

/// Draws a plot without its title. `name` makes its first movement its own.
pub fn show(ui: &mut Ui, plot: &Plot, name: &str, height: f32) {
    let size = vec2(ui.available_width(), height);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(area) {
        return;
    }
    let p = palette(ui);
    let grow = appear(ui.ctx(), Id::unique(("plot", name)), 0.5);
    let picture = picture(plot, (f64::from(area.width()), f64::from(area.height())), false);
    let pointed = response.hover_pos().and_then(|at| {
        let at = at - area.min;
        let at = (f64::from(at.x), f64::from(at.y));
        picture.spots.iter().rev().find(|spot| spot.place.has(at)).copied()
    });
    let painter = ui.painter();
    if let Some(Spot { place: Place::Area(strip), series: None, .. }) = pointed
        && plot.points.is_empty()
    {
        painter.rect_filled(rect(area, &strip), 4.0, p.live.gamma_multiply(0.10));
    }
    // The marks come from the left. The text is there from the start.
    let shown = pos2(area.left() + area.width() * grow, area.bottom());
    let shown = Rect::from_min_max(area.min, shown).intersect(ui.clip_rect());
    let marks = painter.with_clip_rect(shown);
    for mark in &picture.marks {
        let painter = if matches!(mark, Mark::Text { .. }) { painter } else { &marks };
        paint(painter, area, mark, p);
    }
    let Some(spot) = pointed else { return };
    point_out(painter, area, plot, &spot, p);
    tip(&response, plot, &spot);
}

fn point(area: Rect, (x, y): Point) -> Pos2 {
    area.min + vec2(x as f32, y as f32)
}

fn rect(area: Rect, part: &Area) -> Rect {
    Rect::from_min_max(point(area, (part.left, part.top)), point(area, (part.right, part.bottom)))
}

fn color(paint: Paint, p: &Palette) -> Color32 {
    match paint {
        Paint::Series(i) => p.series[i % p.series.len()],
        Paint::Ink => p.ink,
        Paint::Quiet => p.muted,
        Paint::Grid => p.line,
        Paint::Surface => p.base,
        Paint::Heat(part) => p.scale[0].lerp_to_gamma(p.scale[1], part as f32),
        // Zero has no hue, and the two directions are blue and amber.
        Paint::Above(part) => p.line.lerp_to_gamma(p.series[0], part as f32),
        Paint::Below(part) => p.line.lerp_to_gamma(p.series[1], part as f32),
    }
}

fn paint(painter: &Painter, area: Rect, mark: &Mark, p: &Palette) {
    match mark {
        Mark::Rect(part, paint) => {
            painter.rect_filled(rect(area, part), 1.0, color(*paint, p));
        }
        Mark::Line(from, to, paint) => {
            let ends = [point(area, *from), point(area, *to)];
            painter.line_segment(ends, Stroke::new(1.0, color(*paint, p)));
        }
        Mark::Curve(points, paint) => {
            let points = points.iter().map(|at| point(area, *at)).collect();
            painter.line(points, Stroke::new(2.0, color(*paint, p)));
        }
        Mark::Band(places, paint, opacity) => {
            let color = color(*paint, p).gamma_multiply(*opacity as f32);
            let mut mesh = Mesh::default();
            for (i, (x, top, floor)) in (0_u32..).zip(places) {
                mesh.colored_vertex(point(area, (*x, *top)), color);
                mesh.colored_vertex(point(area, (*x, *floor)), color);
                if let Some(before) = (2 * i).checked_sub(2) {
                    mesh.add_triangle(before, before + 1, before + 2);
                    mesh.add_triangle(before + 1, before + 2, before + 3);
                }
            }
            painter.add(Shape::mesh(mesh));
        }
        Mark::Slice(slice, paint) => paint_slice(painter, area, slice, color(*paint, p)),
        Mark::Dot(at, radius, paint) => {
            let edge = Stroke::new(1.0, p.base);
            painter.circle(point(area, *at), *radius as f32, color(*paint, p), edge);
        }
        Mark::Text { at, size, paint, align, text } => {
            let size = *size as f32;
            let font = if size >= 20.0 {
                FontId::new(size, display())
            } else {
                FontId::proportional(size)
            };
            let align = match align {
                Align::Start => Align2::LEFT_BOTTOM,
                Align::Middle => Align2::CENTER_BOTTOM,
                Align::End => Align2::RIGHT_BOTTOM,
            };
            let at = point(area, *at) + vec2(0.0, size * BELOW);
            painter.text(at, align, text, font, color(*paint, p));
        }
    }
}

/// The points on the edge of a slice.
fn edge(area: Rect, slice: &Slice) -> Vec<Pos2> {
    let (from, to) = slice.turn;
    let sides = ((to - from) * SIDES).ceil().max(1.0) as u32;
    let turn = |i: u32| from + (to - from) * f64::from(i) / f64::from(sides);
    (0..=sides).map(|i| point(area, slice.edge(turn(i)))).collect()
}

fn paint_slice(painter: &Painter, area: Rect, slice: &Slice, color: Color32) {
    let edge = edge(area, slice);
    // A slice above a half is not convex, so triangles from the middle fill it.
    let mut mesh = Mesh::default();
    mesh.colored_vertex(point(area, slice.middle), color);
    for (i, at) in (1_u32..).zip(&edge) {
        mesh.colored_vertex(*at, color);
        if i > 1 {
            mesh.add_triangle(0, i - 1, i);
        }
    }
    painter.add(Shape::mesh(mesh));
    // Triangles have hard edges, and a line has soft ones.
    painter.line(edge, Stroke::new(1.0, color));
}

/// Marks the thing under the pointer.
fn point_out(painter: &Painter, area: Rect, plot: &Plot, spot: &Spot, p: &Palette) {
    let line = Stroke::new(2.0, p.ink);
    match &spot.place {
        Place::Slice(slice) => {
            painter.line(edge(area, slice), line);
        }
        Place::Area(part) if !plot.points.is_empty() => {
            painter.circle_stroke(rect(area, part).center(), 6.0, line);
        }
        Place::Area(part) if plot.kind == Kind::Heatmap => {
            painter.rect_stroke(rect(area, part), 1.0, line, StrokeKind::Inside);
        }
        Place::Area(_) => {}
    }
}

/// All digits of a number.
fn digits(amount: Option<Amount>, ty: &Type) -> String {
    match (amount, ty) {
        (None, _) => "No value".into(),
        (Some(amount), Type::Float) => scale::exact(amount.to_f64()),
        (Some(amount), ty) => scale::with_separators(&amount.show(ty)),
    }
}

fn tip(response: &Response, plot: &Plot, spot: &Spot) {
    response.clone().on_hover_ui_at_pointer(|ui| {
        let p = palette(ui);
        if let Some((x, y)) = plot.points.get(spot.group) {
            for (name, amount, ty) in
                [(&plot.x_name, x, &plot.x_type), (&plot.value_name, y, &plot.value_type)]
            {
                ui.label(note(name, p));
                ui.label(title(digits(Some(*amount), ty), 16.0));
            }
            return;
        }
        let group = plot.groups.get(spot.group).map_or(&plot.value_name, |group| &group.label);
        ui.label(note(group, p));
        let value = |i: usize| plot.series[i].values.get(spot.group).copied().flatten();
        let part = |i: usize| {
            let number = |amount: Option<Amount>| amount.map_or(0.0, Amount::to_f64);
            let whole: f64 = match plot.kind {
                Kind::Pie { .. } => plot.series[i].values.iter().map(|v| number(*v)).sum(),
                Kind::Bars(Bars::Share) => (0..plot.series.len()).map(|i| number(value(i))).sum(),
                _ => return String::new(),
            };
            if whole > 0.0 {
                format!(" ({:.1}%)", number(value(i)) / whole * 100.0)
            } else {
                String::new()
            }
        };
        let name = |i: usize| plot.series[i].group.as_ref().map(|group| group.label.as_str());
        if let Some(i) = spot.series.or((plot.series.len() == 1).then_some(0)) {
            ui.label(title(digits(value(i), &plot.value_type) + &part(i), 16.0));
            if let Some(name) = name(i) {
                ui.label(note(name, p));
            }
            return;
        }
        for i in 0..plot.series.len() {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, p.series[i % p.series.len()]);
                ui.label(note(name(i).unwrap_or_default(), p));
                ui.label(title(digits(value(i), &plot.value_type) + &part(i), 14.0));
            });
        }
    });
}
