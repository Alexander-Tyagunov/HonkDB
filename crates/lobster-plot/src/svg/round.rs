//! One large number, and pies.

use std::f64::consts::TAU;

use super::canvas::{self, Align, Area, Canvas};
use super::{COLORS, INK, SURFACE, TEXT};
use crate::{Amount, Shape, scale};

pub(super) fn number(canvas: &mut Canvas, shape: &Shape, area: &Area) {
    let value = shape.series.first().and_then(|series| *series.values.first()?);
    let text = value.map(|value| scale::short(value.to_f64())).unwrap_or_default();
    let (x, y) = area.middle();
    let size = (area.height() * 0.5).clamp(24.0, 96.0);
    canvas.text((x, y + size / 3.0), size, INK, Align::Middle, &text, area.width());
}

/// Slices from the top to the right, with their names and shares next to the pie.
pub(super) fn pie(canvas: &mut Canvas, shape: &Shape, area: &Area, has_hole: bool) {
    let Some(series) = shape.series.first() else { return };
    let values: Vec<f64> =
        series.values.iter().map(|value| value.map_or(0.0, Amount::to_f64)).collect();
    let sum: f64 = values.iter().sum();
    if sum <= 0.0 {
        return;
    }
    let radius = (area.height() / 2.0).min(area.width() / 4.0);
    let middle = (area.left + radius, f64::midpoint(area.top, area.bottom));
    let at = |part: f64, radius: f64| {
        let angle = part * TAU;
        (middle.0 + radius * angle.sin(), middle.1 - radius * angle.cos())
    };
    let names = area.left + 2.0 * radius + 28.0;
    let first = middle.1 - (values.len() as f64 - 1.0) * 11.0;
    let mut start = 0.0;
    for (i, ((value, group), color)) in values.iter().zip(&shape.groups).zip(COLORS).enumerate() {
        let part = value / sum;
        if part > 0.999_999 {
            canvas.dot(middle, radius, color);
        } else if part > 0.0 {
            let (from, to) = (at(start, radius), at(start + part, radius));
            let is_large = u8::from(part > 0.5);
            let path = format!(
                "M{:.2} {:.2}L{:.2} {:.2}A{radius:.2} {radius:.2} 0 {is_large} 1 {:.2} {:.2}Z",
                middle.0, middle.1, from.0, from.1, to.0, to.1
            );
            canvas.fill(&path, color, 1.0);
        }
        start += part;
        let y = first + i as f64 * 22.0;
        canvas.rect((names, y - 5.0), (10.0, 10.0), color);
        let share = format!("{:.1}%", part * 100.0);
        let room = area.right - names - 16.0;
        let share_width = canvas::width(&share, TEXT) + 8.0;
        let place = (names + 16.0, y + 4.0);
        canvas.text(place, TEXT, INK, Align::Start, &group.label, room - share_width);
        canvas.text((area.right, y + 4.0), TEXT, INK, Align::End, &share, share_width);
    }
    // White lines separate two slices with similar colors.
    let mut start = 0.0;
    for value in values.iter().filter(|value| **value > 0.0 && **value < sum) {
        canvas.separate(middle, at(start, radius));
        start += value / sum;
    }
    if has_hole {
        canvas.dot(middle, radius * 0.6, SURFACE);
        let text = scale::short(sum);
        let place = (middle.0, middle.1 + 6.0);
        canvas.text(place, 18.0, INK, Align::Middle, &text, radius);
    }
}
