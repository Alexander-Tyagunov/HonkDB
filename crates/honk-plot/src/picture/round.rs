//! One large number, and pies.

use super::{Align, Area, Mark, Paint, Picture, Place, Slice, Spot, TEXT, number, text_width};
use crate::digits::Digits;
use crate::tip::digits;
use crate::{Shape, scale};

impl Picture {
    pub(super) fn number(&mut self, shape: &Shape, area: &Area) {
        let value = shape.series.first().and_then(|series| *series.values.first()?);
        let text = value.map(|value| scale::short(value.to_f64())).unwrap_or_default();
        let (x, y) = area.middle();
        let size = (area.height() * 0.5).clamp(24.0, 96.0);
        let at = (x, y + size / 3.0);
        self.text(at, size, Paint::Ink, Align::Middle, &text, area.width());
        // The large number is a round one, and there is room for all its digits.
        let exact = digits(value, &shape.value_type);
        if shape.digits == Digits::All && exact != text {
            // A number that loses its end would be another one, so it gets smaller.
            let fits = area.width() * 0.98 / text_width(&exact, 1.0).max(1.0);
            let small = (size * 0.25).clamp(12.0, 20.0).min(fits);
            let at = (x, at.1 + size * 0.1 + small * 1.4);
            self.text(at, small, Paint::Quiet, Align::Middle, &exact, area.width());
        }
        self.spots.push(Spot { place: Place::Area(*area), group: 0, series: Some(0) });
    }

    /// Slices from the top to the right, with their names and shares next to the pie.
    pub(super) fn pie(&mut self, shape: &Shape, area: &Area, has_hole: bool) {
        let Some(series) = shape.series.first() else { return };
        let values: Vec<f64> = series.values.iter().map(|value| number(*value)).collect();
        let sum: f64 = values.iter().sum();
        if sum <= 0.0 {
            return;
        }
        let radius = (area.height() / 2.0).min(area.width() / 4.0);
        let middle = (area.left + radius, f64::midpoint(area.top, area.bottom));
        let names = area.left + 2.0 * radius + 28.0;
        // The shares stand near the names, and not at the far side of a wide window.
        let widest = shape.groups.iter().map(|group| text_width(&group.label, TEXT));
        let right = area.right.min(names + widest.fold(0.0, f64::max) + 96.0);
        let first = middle.1 - (values.len() as f64 - 1.0) * 11.0;
        let mut start = 0.0;
        let mut starts = Vec::new();
        for (i, (value, group)) in values.iter().zip(&shape.groups).enumerate() {
            let part = value / sum;
            let paint = group.paint(i);
            let slice = Slice { middle, radius, turn: (start, (start + part).min(1.0)) };
            if part > 0.0 {
                self.marks.push(Mark::Slice(slice, paint));
                self.spots.push(Spot { place: Place::Slice(slice), group: i, series: Some(0) });
                starts.push(slice.edge(start));
            }
            start += part;
            let y = first + i as f64 * 22.0;
            self.key((names, y - 5.0), paint);
            let share = format!("{:.1}%", part * 100.0);
            let room = right - names - 16.0;
            let wide = text_width(&share, TEXT) + 8.0;
            let at = (names + 16.0, y + 4.0);
            self.text(at, TEXT, Paint::Ink, Align::Start, &group.label, room - wide);
            self.text((right, y + 4.0), TEXT, Paint::Ink, Align::End, &share, wide);
            let row = Area { left: names, top: y - 11.0, right, bottom: y + 11.0 };
            self.spots.push(Spot { place: Place::Area(row), group: i, series: Some(0) });
        }
        // Lines in the color of the page separate two slices with similar colors.
        if starts.len() > 1 {
            let line = |edge| Mark::Curve(vec![middle, edge], Paint::Surface);
            self.marks.extend(starts.into_iter().map(line));
        }
        if has_hole {
            self.marks.push(Mark::Dot(middle, radius * 0.6, Paint::Surface));
            let at = (middle.0, middle.1 + 6.0);
            self.text(at, 18.0, Paint::Ink, Align::Middle, &scale::short(sum), radius);
        }
    }
}
