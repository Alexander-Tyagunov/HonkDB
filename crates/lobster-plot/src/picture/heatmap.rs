//! Colors for two groups.

use lobster_core::Type;

use super::axes::GAP;
use super::{Align, Area, Mark, Paint, Picture, Place, Spot, TEXT, range, text_width};
use crate::{Shape, scale};

impl Picture {
    pub(super) fn heatmap(&mut self, shape: &Shape, area: &Area) {
        let label = |i: usize| shape.series[i].group.as_ref().map_or("", |group| &*group.label);
        let widest = (0..shape.series.len()).map(|i| text_width(label(i), TEXT));
        let side = widest.fold(0.0, f64::max).min(area.width() * 0.3) + 8.0;
        let inner = Area { left: area.left + side, bottom: area.bottom - 46.0, ..*area };
        let wide = inner.width() / shape.groups.len().max(1) as f64;
        let high = inner.height() / shape.series.len().max(1) as f64;
        let gap = if wide > 3.0 * GAP { GAP } else { 0.0 };
        let values = shape.series.iter().flat_map(|series| &series.values).flatten();
        let (least, most) = range(values.map(|value| value.to_f64()));
        let paint = |value: f64| {
            let far = most.abs().max(least.abs());
            if least >= 0.0 {
                Paint::Heat((value - least) / (most - least).max(f64::MIN_POSITIVE))
            } else if value < 0.0 {
                Paint::Below(-value / far)
            } else {
                Paint::Above(value / far)
            }
        };
        for (s, series) in shape.series.iter().enumerate() {
            let top = inner.top + high * s as f64;
            let place = (inner.left - 8.0, top + high / 2.0 + 4.0);
            self.text(place, TEXT, Paint::Ink, Align::End, label(s), side - 8.0);
            for (i, value) in series.values.iter().enumerate() {
                let Some(value) = value else { continue };
                let left = inner.left + wide * i as f64;
                let cell = Area { left, top, right: left + wide - gap, bottom: top + high - GAP };
                self.marks.push(Mark::Rect(cell, paint(value.to_f64())));
                self.spots.push(Spot { place: Place::Area(cell), group: i, series: Some(s) });
            }
        }
        self.names(shape, &inner, |i| inner.left + wide * (i as f64 + 0.5));
        // The colors and their numbers.
        let y = area.bottom - 12.0;
        // From the left side, so that all of them fit also in a small window.
        let mut x = area.left;
        let mut last = None;
        for i in 0..5 {
            let mut value = least + (most - least) * f64::from(i) / 4.0;
            if shape.value_type == Type::Int {
                value = value.round();
                // A few small counts have fewer steps than colors.
                if last == Some(value) {
                    continue;
                }
                last = Some(value);
            }
            let text = scale::short(value);
            if x + 16.0 + text_width(&text, TEXT) > area.right {
                break;
            }
            self.key((x, y), paint(value));
            self.text((x + 16.0, y + 9.0), TEXT, Paint::Quiet, Align::Start, &text, 60.0);
            x += text_width(&text, TEXT) + 32.0;
        }
    }
}
