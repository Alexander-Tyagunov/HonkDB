//! The queries and the drawings of the charts.

use eframe::egui::{Align2, FontId, Id, Rect, Sense, Ui, Vec2, pos2, vec2};
use egui_plot::{Bar, BarChart, HoverPosition, Line, Plot, PlotPoints};
use lobster_core::{Collection, QueryOptions, QueryResult, Snapshot, Type, Value};

use crate::grid::{self, record_name, with_separators};
use crate::theme::palette;

/// A category with more values than this does not fit in a chart.
const MAX_GROUPS: usize = 40;
const TOP: usize = 8;
const BINS: usize = 28;
const HEIGHT: f32 = 230.0;

/// One chart, with the query that made it.
pub struct Chart {
    pub title: String,
    pub query: String,
    kind: Kind,
}

enum Kind {
    /// One bar for each name, from high to low.
    Bars(Vec<(String, f64)>),
    /// One value for each month.
    Time(Vec<(String, f64)>),
    /// The number of records in each step from `start`.
    Histogram { start: f64, step: f64, counts: Vec<u32> },
}

/// What a chart measures.
#[derive(Clone, PartialEq, Eq)]
pub enum Measure {
    Count,
    Sum(String),
}

impl Measure {
    pub fn name(&self) -> String {
        match self {
            Self::Count => "Number of records".into(),
            Self::Sum(field) => format!("Sum of {field}"),
        }
    }

    fn agg(&self) -> String {
        match self {
            Self::Count => "agg n = count()".into(),
            Self::Sum(field) => format!("agg n = sum({field})"),
        }
    }
}

/// Selects the charts that say something about a collection, and runs their queries.
pub fn select(snapshot: &Snapshot, schema: &Collection, measure: &Measure) -> Vec<Chart> {
    let (name, agg, what) = (&schema.name, measure.agg(), measure.name());
    let mut charts = Vec::new();
    for field in schema.fields.iter().filter(|f| matches!(f.ty, Type::Date | Type::Timestamp)) {
        let query =
            format!("{name} | where {0} != null | group t = month({0}) | {agg}", field.name);
        if let Some(points) = groups(snapshot, &query, None)
            && points.len() > 2
        {
            let title = format!("{what} by month of {}", field.name);
            charts.push(Chart { title, query, kind: Kind::Time(points) });
        }
    }
    for path in categories(snapshot, schema) {
        let query = format!("{name} | group {path} | {agg} | sort -n");
        if let Some(mut bars) = groups(snapshot, &query, None)
            && bars.len() <= MAX_GROUPS
            && bars.iter().filter(|(label, _)| !label.is_empty()).count() > 1
        {
            bars.truncate(TOP);
            charts.push(Chart {
                title: format!("{what} by {path}"),
                query,
                kind: Kind::Bars(bars),
            });
        }
    }
    for field in &schema.fields {
        let Type::Link(target) = &field.ty else { continue };
        let query = format!("{name} | group {} | {agg} | sort -n | take {TOP}", field.name);
        if let Some(bars) = groups(snapshot, &query, Some(target))
            && bars.len() > 1
        {
            let title = format!("{what} by {}, top {TOP}", field.name);
            charts.push(Chart { title, query, kind: Kind::Bars(bars) });
        }
    }
    for field in schema.fields.iter().filter(|f| grid::is_number(&f.ty)) {
        let query = format!("{name} | select {}", field.name);
        if let Some(kind) = run(snapshot, &query).and_then(|result| histogram(&result)) {
            charts.push(Chart { title: format!("Distribution of {}", field.name), query, kind });
        }
    }
    charts
}

/// The fields with text or a boolean, in the collection and in the records that it links to.
pub fn categories(snapshot: &Snapshot, schema: &Collection) -> Vec<String> {
    let is_category = |ty: &Type| matches!(ty, Type::String | Type::Bool);
    let own = schema.fields.iter().filter(|f| is_category(&f.ty)).map(|f| f.name.clone());
    let mut paths: Vec<String> = own.collect();
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty
            && let Ok(target) = snapshot.catalog().collection(target)
        {
            let linked = target.fields.iter().filter(|f| is_category(&f.ty));
            paths.extend(linked.map(|f| format!("{}.{}", field.name, f.name)));
        }
    }
    paths
}

fn run(snapshot: &Snapshot, query: &str) -> Option<QueryResult> {
    snapshot.query(query, &QueryOptions::default()).ok()
}

/// Reads rows of a group and a number. A link gets the name of its record.
fn groups(snapshot: &Snapshot, query: &str, link: Option<&str>) -> Option<Vec<(String, f64)>> {
    let rows = run(snapshot, query)?.rows;
    let named = rows.iter().map(|row| {
        let name = match (&row[0], link) {
            (Value::Int(id), Some(target)) => {
                // Two customers can have the same name.
                format!("{} ({id})", record_name(snapshot, target, *id))
            }
            (value, _) => grid::text(value),
        };
        (name, row[1].as_f64().unwrap_or_default())
    });
    Some(named.collect())
}

fn histogram(result: &QueryResult) -> Option<Kind> {
    let values: Vec<f64> = result.rows.iter().filter_map(|row| row[0].as_f64()).collect();
    let start = values.iter().copied().reduce(f64::min)?;
    let end = values.iter().copied().reduce(f64::max)?;
    if start >= end {
        return None;
    }
    let mut step = (end - start) / BINS as f64;
    if values.iter().all(|v| v.fract() == 0.0) {
        // A step with a part of a whole number would leave gaps between the bars.
        step = ((end - start + 1.0) / BINS as f64).ceil();
    }
    let mut counts = vec![0; BINS];
    for value in values {
        counts[(((value - start) / step) as usize).min(BINS - 1)] += 1;
    }
    let used = counts.iter().rposition(|count| *count > 0)? + 1;
    counts.truncate(used);
    Some(Kind::Histogram { start, step, counts })
}

/// Draws a chart.
pub fn draw(ui: &mut Ui, chart: &Chart) {
    match &chart.kind {
        Kind::Bars(bars) => draw_bars(ui, &chart.title, bars),
        Kind::Time(points) => draw_time(ui, &chart.title, points),
        Kind::Histogram { start, step, counts } => {
            draw_histogram(ui, &chart.title, *start, *step, counts);
        }
    }
}

/// Bars from left to right, with the name before and the number after each bar.
fn draw_bars(ui: &mut Ui, title: &str, bars: &[(String, f64)]) {
    let p = palette(ui);
    let size = vec2(ui.available_width(), HEIGHT);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    let max = bars.iter().map(|(_, value)| *value).fold(0.0, f64::max);
    if max <= 0.0 {
        return;
    }
    let grow = ui.ctx().animate_bool_with_time(Id::unique(("grow", title)), true, 0.5);
    let font = FontId::proportional(13.0);
    let left = area.left() + (area.width() * 0.32).min(170.0);
    let full = area.right() - left - 72.0;
    let line = (area.height() / bars.len() as f32).min(32.0);
    let names = Rect::from_x_y_ranges(area.left()..=left - 8.0, area.y_range());
    let names = ui.painter().with_clip_rect(names);
    for (i, (name, value)) in bars.iter().enumerate() {
        let y = area.top() + line * (i as f32 + 0.5);
        let at = pos2(area.left(), y);
        names.text(at, Align2::LEFT_CENTER, or_empty(name), font.clone(), p.ink);
        let width = full * (value / max).max(0.0) as f32 * grow;
        let bar = Rect::from_min_size(pos2(left, y - line * 0.32), Vec2::new(width, line * 0.64));
        ui.painter().rect_filled(bar, 3.0, p.live);
        let at = pos2(left + width + 7.0, y);
        ui.painter().text(at, Align2::LEFT_CENTER, short(*value), font.clone(), p.muted);
    }
    let pointed = response.hover_pos().map(|at| ((at.y - area.top()) / line) as usize);
    if let Some((name, value)) = pointed.and_then(|i| bars.get(i)) {
        response.on_hover_text_at_pointer(format!("{}: {}", or_empty(name), exact(*value)));
    }
}

/// The name of a group. A null has no text.
pub fn or_empty(name: &str) -> &str {
    if name.is_empty() { "Empty" } else { name }
}

fn draw_time(ui: &mut Ui, title: &str, points: &[(String, f64)]) {
    let p = palette(ui);
    let values: Vec<[f64; 2]> =
        points.iter().enumerate().map(|(i, (_, value))| [i as f64, *value]).collect();
    let line = Line::new(title, PlotPoints::from(values)).color(p.live).width(2.5).fill(0.0);
    // The names go out of this function with the plot, so it needs its own copy.
    let names: Vec<String> = points.iter().map(|(name, _)| name.clone()).collect();
    let hover = points.to_vec();
    plot(title)
        .x_axis_formatter(move |mark, _| {
            let is_month = mark.value >= 0.0 && mark.value.fract() == 0.0;
            names.get(mark.value as usize).filter(|_| is_month).cloned().unwrap_or_default()
        })
        .label_formatter(move |at| match at {
            HoverPosition::NearDataPoint { index, .. } => {
                hover.get(*index).map(|(name, value)| format!("{name}: {}", exact(*value)))
            }
            HoverPosition::Elsewhere { .. } => None,
        })
        .show(ui, |plot| plot.line(line));
}

fn draw_histogram(ui: &mut Ui, title: &str, start: f64, step: f64, counts: &[u32]) {
    let bar = |(i, count): (usize, &u32)| {
        let from = start + i as f64 * step;
        let name = format!("{} to {}", exact(from), exact(from + step));
        Bar::new(from + step / 2.0, f64::from(*count)).width(step * 0.92).name(name)
    };
    let bars = counts.iter().enumerate().map(bar).collect();
    let text = |bar: &Bar, _: &BarChart| format!("{}: {} records", bar.name, exact(bar.value));
    let color = palette(ui).live;
    let chart = BarChart::new(title, bars).color(color).element_formatter(Box::new(text));
    plot(title).label_formatter(|_| None).show(ui, |plot| plot.bar_chart(chart));
}

/// A plot that does not take the scroll wheel from the page.
fn plot<'a>(title: &str) -> Plot<'a> {
    Plot::new(title)
        .height(HEIGHT)
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .allow_boxed_zoom(false)
        .allow_axis_zoom_drag(false)
        .show_grid([false, true])
        .show_crosshair(false)
        .include_y(0.0)
        .y_axis_formatter(|mark, _| short(mark.value))
}

/// A number with all its digits, up to two after the point.
fn exact(value: f64) -> String {
    let text = if value.fract() == 0.0 { format!("{value:.0}") } else { format!("{value:.2}") };
    with_separators(&text)
}

/// A number for an axis: `1.8M`.
pub fn short(value: f64) -> String {
    let size = value.abs();
    let units = [(1e9, 1e9, "B"), (1e6, 1e6, "M"), (1e4, 1e3, "k")];
    match units.into_iter().find(|(from, ..)| size >= *from) {
        Some((_, unit, name)) => format!("{:.1}{name}", value / unit).replace(".0", ""),
        None => exact(value),
    }
}
