//! The first chart of the Charts page: a table of two things that split the records. `lanes.rs`
//! draws it flat, and this file also draws it as lit blocks.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{
    Align2, CursorIcon, FontId, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use lobster_core::{Collection, Snapshot, Type, Value, Zone};
use lobster_plot::{Bucket, Kind, Plot, Source};

use crate::app::Action;
use crate::charts::{Measure, agg, categories, fits, full_months, or_empty, plain, run, sentence};
use crate::grid;
use crate::scale::{
    Tick, exact, month_name, month_short, month_step, numbers, parse_month, round_step, short,
};
use crate::scene::Camera;
use crate::shot;
use crate::stage::{self, Scene};
use crate::theme::{appear, display, glide, note, palette, strong, title};

/// More rows hide each other.
const MAX_ROWS: usize = 7;
const MAX_VALUES: usize = 12;
const MAX_MONTHS: i64 = 24;
const BINS: usize = 18;
/// The first turn and tilt of the blocks. The tilt is high, so that a row does not hide the next.
const START: Vec2 = vec2(0.30, 0.74);
/// How far a drag can turn and tilt them.
const TURN: (f32, f32) = (-0.55, 0.55);
const TILT: (f32, f32) = (0.30, 1.25);

/// What the columns are.
enum Columns {
    /// Months of a date field, from the first one.
    Months { path: String, first: i64 },
    /// Steps of a number field.
    Steps { path: String, start: f64, step: f64 },
}

/// A value for each row and column.
pub struct Table {
    pub title: String,
    pub what: String,
    pub query: String,
    /// What the values are.
    pub measure: String,
    /// The same table for the Plot page. A plot has no steps of a number with a second group.
    pub plot: Option<Plot>,
    collection: String,
    row_path: String,
    columns: Columns,
    pub names: Vec<String>,
    /// `values[row][column]`
    pub values: Vec<Vec<f64>>,
    pub highest: (usize, usize),
}

/// How the user looks at the table.
#[derive(Default)]
pub struct Look {
    /// The turn and the tilt that a drag adds.
    turned: Vec2,
    done: Arc<AtomicU32>,
}

/// Selects the two things that split the records best, and reads the table.
pub fn select(snapshot: &Snapshot, schema: &Collection, measure: &Measure) -> Option<Table> {
    let rows: Vec<String> = categories(snapshot, schema);
    let dates = paths(snapshot, schema, |ty| matches!(ty, Type::Date | Type::Timestamp));
    let numbers = paths(snapshot, schema, grid::is_number);
    // The split with the most rows says the most. A few of each are enough: more queries
    // make the page slow.
    let found = dates.iter().take(2).find_map(|date| {
        let tables = rows.iter().take(4);
        let tables = tables.filter_map(|row| months(snapshot, schema, date, row, measure));
        tables.reduce(|a, b| if b.names.len() > a.names.len() { b } else { a })
    });
    found.or_else(|| {
        let own = numbers.iter().filter(|path| !path.contains('.'));
        own.take(3).find_map(|number| {
            rows.iter().take(3).find_map(|row| steps(snapshot, schema, number, row, measure))
        })
    })
}

/// The fields of a kind, in the collection and in the records that it links to.
fn paths(snapshot: &Snapshot, schema: &Collection, is_kind: fn(&Type) -> bool) -> Vec<String> {
    let own = schema.fields.iter().filter(|f| is_kind(&f.ty)).map(|f| f.name.clone());
    let mut paths: Vec<String> = own.collect();
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty
            && let Ok(target) = snapshot.catalog().collection(target)
        {
            let linked = target.fields.iter().filter(|f| is_kind(&f.ty));
            paths.extend(linked.map(|f| format!("{}.{}", field.name, f.name)));
        }
    }
    paths
}

fn months(
    snapshot: &Snapshot,
    schema: &Collection,
    date: &str,
    row: &str,
    measure: &Measure,
) -> Option<Table> {
    let name = &schema.name;
    let query = format!("{name} | group t = month({date}), c = {row} | {}", agg(measure));
    let (from, to) = full_months(snapshot, name, date)?;
    let first = from.max(to - MAX_MONTHS + 1);
    if to - first < 3 {
        return None;
    }
    let cells = run(snapshot, &query)?.rows.into_iter().filter_map(|row| {
        let month = parse_month(&grid::text(&row[0], Zone::UTC))?;
        let column = usize::try_from(month - first).ok().filter(|_| month <= to)?;
        Some((column, grid::text(&row[1], Zone::UTC), row[2].as_f64()?))
    });
    let columns = Columns::Months { path: date.to_owned(), first };
    let what =
        format!("{} by {} and {}. Whole months only", measure.name(), plain(date), plain(row));
    let count = (to - first + 1) as usize;
    let table = build(name, row, columns, count, cells.collect(), what, query)?;
    // The Plot page has all months, and also the ones with a part of their days.
    let plot = Plot {
        x: Some(date.to_owned()),
        bucket: Some(Bucket::Month),
        split: Some(row.to_owned()),
        measure: measure.clone(),
        ..Plot::new(Source::Collection(name.clone()), Kind::Heatmap)
    };
    Some(Table { measure: measure.name(), plot: Some(plot), ..table })
}

fn steps(
    snapshot: &Snapshot,
    schema: &Collection,
    number: &str,
    row: &str,
    measure: &Measure,
) -> Option<Table> {
    let name = &schema.name;
    // The sum of a number for steps of the same number says nothing.
    let value = match measure {
        Measure::Sum(field) if field != number => format!(", v = {field}"),
        _ => String::new(),
    };
    let query = format!("{name} | where {number} != null | select n = {number}, c = {row}{value}");
    let rows = run(snapshot, &query)?.rows;
    let number_of = |row: &Vec<Value<'static>>| row[0].as_f64().filter(|v| v.is_finite());
    let mut sorted: Vec<f64> = rows.iter().filter_map(number_of).collect();
    sorted.sort_by(f64::total_cmp);
    // A few very high values must not press all others into one step.
    let (low, high) = (*sorted.first()?, sorted[(sorted.len() - 1) * 99 / 100]);
    if high <= low {
        return None;
    }
    let step = round_step(high - low, BINS);
    let start = (low / step).floor() * step;
    let count = (((high - start) / step).floor() as usize + 1).min(BINS * 2);
    if count < 4 {
        return None;
    }
    let cells = rows.iter().filter_map(|row| {
        let column = ((number_of(row)? - start) / step) as usize;
        let value = if value.is_empty() { 1.0 } else { row[2].as_f64()? };
        (column < count).then(|| (column, grid::text(&row[1], Zone::UTC), value))
    });
    let columns = Columns::Steps { path: number.to_owned(), start, step };
    let measure = if value.is_empty() { Measure::Count.name() } else { measure.name() };
    let what = format!("{measure} by {number} and {}. The highest 1% is not here", plain(row));
    let table = build(name, row, columns, count, cells.collect(), what, query)?;
    Some(Table { measure, ..table })
}

fn build(
    collection: &str,
    row_path: &str,
    columns: Columns,
    count: usize,
    cells: Vec<(usize, String, f64)>,
    what: String,
    query: String,
) -> Option<Table> {
    if cells.iter().any(|(.., value)| *value < 0.0) {
        return None;
    }
    let mut rows: Vec<(String, Vec<f64>)> = Vec::new();
    for (column, name, value) in cells {
        let at = rows.iter().position(|(n, _)| *n == name).unwrap_or_else(|| {
            rows.push((name, vec![0.0; count]));
            rows.len() - 1
        });
        rows[at].1[column] += value;
        // A field with more values is a name and not a category.
        if rows.len() > MAX_VALUES {
            return None;
        }
    }
    if !rows.iter().all(|row| fits(row.1.iter().copied())) {
        return None;
    }
    let sum = |row: &(String, Vec<f64>)| row.1.iter().sum::<f64>();
    rows.sort_by(|a, b| sum(b).total_cmp(&sum(a)));
    rows.truncate(MAX_ROWS);
    if rows.len() < 2 {
        return None;
    }
    let (names, values): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    let cell = |(r, c): &(usize, usize)| -> f64 {
        let row: &Vec<f64> = &values[*r];
        row[*c]
    };
    let all = (0..names.len()).flat_map(|r| (0..count).map(move |c| (r, c)));
    let highest = all.max_by(|a, b| cell(a).total_cmp(&cell(b)))?;
    let mut table = Table {
        title: String::new(),
        what,
        query,
        measure: String::new(),
        plot: None,
        collection: collection.to_owned(),
        row_path: row_path.to_owned(),
        columns,
        names,
        highest,
        values,
    };
    let top = or_empty(&table.names[0]);
    let (row, column) = highest;
    let peak = or_empty(&table.names[row]);
    let place = match &table.columns {
        Columns::Months { .. } => format!("in {}", table.column_name(column)),
        Columns::Steps { path, .. } => format!("at {} {path}", table.column_name(column)),
    };
    let first = if row == 0 {
        format!("{top} leads, with its peak {place}")
    } else {
        format!("{top} leads, but the peak is {peak} {place}")
    };
    table.title = sentence(&first);
    Some(table)
}

impl Table {
    /// The names of the columns and of the rows.
    pub fn axis_names(&self) -> (String, String) {
        let (Columns::Months { path, .. } | Columns::Steps { path, .. }) = &self.columns;
        (plain(path), plain(&self.row_path))
    }

    pub fn column_name(&self, column: usize) -> String {
        match &self.columns {
            Columns::Months { first, .. } => month_name(first + column as i64),
            Columns::Steps { start, step, .. } => {
                let from = start + step * column as f64;
                format!("{} to {}", short(from), short(from + step))
            }
        }
    }

    /// The condition for the records of one block.
    fn filter(&self, row: usize, column: usize) -> String {
        let name = &self.names[row];
        let category = if name.is_empty() {
            format!("{} = null", self.row_path)
        } else {
            let text = name.replace('\\', "\\\\").replace('"', "\\\"");
            // The two names of a boolean are not text.
            let is_bool = matches!(name.as_str(), "true" | "false");
            if is_bool {
                format!("{} = {text}", self.row_path)
            } else {
                format!("{} = \"{text}\"", self.row_path)
            }
        };
        match &self.columns {
            Columns::Months { path, first } => {
                let month = first + column as i64;
                let text = format!("{:04}-{:02}", month.div_euclid(12), month.rem_euclid(12) + 1);
                format!("month({path}) = \"{text}\" and {category}")
            }
            Columns::Steps { path, start, step } => {
                let from = start + step * column as f64;
                format!("{path} >= {from} and {path} < {} and {category}", from + step)
            }
        }
    }

    /// The way to the records of one block.
    pub fn browse(&self, row: usize, column: usize) -> Action {
        Action::Browse { collection: self.collection.clone(), filter: self.filter(row, column) }
    }

    /// Draws the table as blocks. A click on a block shows its records.
    pub fn show_blocks(&self, ui: &mut Ui, look: &mut Look, height: f32) -> Option<Action> {
        let size = vec2(ui.available_width(), height);
        let (slot, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        // The stage goes to the edges of the window, without a frame.
        let area = slot.expand2(vec2(24.0, 0.0));
        if !ui.is_rect_visible(area) {
            return None;
        }
        let id = Id::unique(("stage", &self.query));
        let grow = appear(ui.ctx(), id, 1.1);
        let drag = response.drag_delta();
        look.turned += vec2(-drag.x * 0.005, drag.y * 0.004);
        look.turned = look.turned.clamp(
            vec2(TURN.0 - START.x, TILT.0 - START.y),
            vec2(TURN.1 - START.x, TILT.1 - START.y),
        );
        let turn = glide(ui.ctx(), id.with("turn"), look.turned.x);
        let tilt = glide(ui.ctx(), id.with("tilt"), look.turned.y);

        let (columns, rows) = (self.values[0].len(), self.names.len());
        // A wide window gets a wide grid, and a high one gets high blocks.
        let shape = (area.width() / area.height()).clamp(1.0, 2.6);
        let half = [1.05 * shape, 1.05, (rows as f32 * 0.26).clamp(0.7, 1.6)];
        let camera = Camera { turn: START.x + turn, tilt: START.y + tilt, ..fit(area, half) };
        let p = palette(ui);
        let max = self.values[self.highest.0][self.highest.1].max(f64::EPSILON);
        let cell = |i: usize| {
            let (r, c) = (i / columns, i % columns);
            let part = (self.values[r][c] / max) as f32;
            // The blocks come up from the left to the right.
            let late = c as f32 / columns as f32 * 0.5;
            let up = ((grow * 1.5 - late).clamp(0.0, 1.0)).powi(2);
            let glow = if (r, c) == self.highest { 1.0 } else { 0.0 };
            [part * up, part * part, glow * up, 0.0]
        };
        let scene = Scene {
            columns,
            rows,
            half,
            cells: (0..columns * rows).map(cell).collect(),
            camera,
            scale: self.scale(max).first().map_or(0.0, |tick| (tick.at / max) as f32),
            is_dark: p.is_dark,
            colors: [p.scale[0], p.scale[1], p.hot],
        };
        let pointer = response.hover_pos().filter(|_| !response.dragged());
        let block = pointer.and_then(|at| scene.cell_at(at));
        let pointed = block.map(|i| (i / columns, i % columns));
        stage::paint(
            &ui.painter().with_clip_rect(area.intersect(ui.clip_rect().expand2(vec2(24.0, 0.0)))),
            scene,
            block,
            &look.done,
        );
        if look.done.load(Ordering::Relaxed) < stage::FRAMES {
            // The light of a picture must be clean.
            shot::wait(ui.ctx());
        }
        self.show_scale(ui, &camera, half, max, grow);
        self.show_names(ui, area, &camera, half, pointed, grow);

        let (row, column) = pointed?;
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(title(exact(self.values[row][column]), 18.0));
            ui.label(format!("{}, {}", or_empty(&self.names[row]), self.column_name(column)));
            ui.label(note("Click to see these records", p));
        });
        response.clicked().then(|| self.browse(row, column))
    }

    /// Round values up to the highest block.
    pub fn scale(&self, max: f64) -> Vec<Tick> {
        numbers(0.0, max, 4).into_iter().filter(|tick| tick.at > 0.0).collect()
    }

    /// The numbers of the lines behind the blocks.
    fn show_scale(&self, ui: &Ui, camera: &Camera, half: [f32; 3], max: f64, grow: f32) {
        let ink = palette(ui).muted.gamma_multiply(grow);
        // The names of the rows are at the other end.
        let (edge, align) = if camera.turn >= 0.0 {
            (half[0] + 0.05, Align2::LEFT_CENTER)
        } else {
            (-half[0] - 0.05, Align2::RIGHT_CENTER)
        };
        for tick in self.scale(max) {
            let height = (tick.at / max) as f32 * half[1];
            let (at, _) = camera.project([edge, height, -half[2] - 0.12]);
            ui.painter().text(at, align, tick.text, FontId::proportional(11.5), ink);
        }
    }

    fn show_names(
        &self,
        ui: &Ui,
        area: Rect,
        camera: &Camera,
        half: [f32; 3],
        pointed: Option<(usize, usize)>,
        grow: f32,
    ) {
        let p = palette(ui);
        let painter =
            ui.painter().with_clip_rect(area.intersect(ui.clip_rect().expand2(vec2(24.0, 0.0))));
        let (columns, rows) = (self.values[0].len(), self.names.len());
        let x = |c: f32| (c / columns as f32 * 2.0 - 1.0) * half[0];
        let z = |r: f32| (r / rows as f32 * 2.0 - 1.0) * half[2];
        let quiet = p.ink.gamma_multiply(0.72 * grow);
        // The names of the rows are at the edge that no block hides.
        let is_left = camera.turn >= 0.0;
        for (row, name) in self.names.iter().enumerate() {
            let edge = if is_left { -half[0] - 0.26 } else { half[0] + 0.26 };
            let (at, _) = camera.project([edge, 0.0, z(row as f32 + 0.5)]);
            let align = if is_left { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
            let ink = if pointed.is_some_and(|(r, _)| r == row) { p.ink } else { quiet };
            painter.text(at, align, or_empty(name), FontId::proportional(12.5), ink);
        }
        let mut free = f32::MIN;
        for (at, text) in self.marks(columns, (area.width() / 90.0) as usize) {
            let (at, _) = camera.project([x(at), 0.0, half[2] + 0.13]);
            let text = painter.layout_no_wrap(text, FontId::proportional(12.0), quiet);
            let place = Align2::CENTER_CENTER.anchor_size(at, text.size());
            if place.left() > free {
                free = place.right() + 12.0;
                painter.galley(place.min, text, quiet);
            }
        }
        self.show_highest(
            ui,
            &painter,
            camera,
            [x(self.highest.1 as f32 + 0.5), half[1], z(self.highest.0 as f32 + 0.5)],
            grow,
        );
    }

    /// The name and the number of the highest block, over it.
    fn show_highest(
        &self,
        ui: &Ui,
        painter: &eframe::egui::Painter,
        camera: &Camera,
        top: [f32; 3],
        grow: f32,
    ) {
        let on = ((grow - 0.75) * 4.0).clamp(0.0, 1.0);
        if on <= 0.0 {
            return;
        }
        let p = palette(ui);
        let (row, column) = self.highest;
        let (at, _) = camera.project(top);
        let end = pos2(at.x, at.y - 30.0 * on);
        painter.line_segment(
            [at - vec2(0.0, 6.0), end],
            Stroke::new(1.0, p.ink.gamma_multiply(0.6 * on)),
        );
        let number = short(self.values[row][column]);
        let number =
            painter.layout_no_wrap(number, FontId::new(26.0, display()), p.ink.gamma_multiply(on));
        let name = format!("{}, {}", or_empty(&self.names[row]), self.column_name(column));
        let name =
            painter.layout_no_wrap(name, FontId::new(12.5, strong()), p.ink.gamma_multiply(on));
        let wide = number.size().x.max(name.size().x);
        // The text goes to the side with more room.
        let left = if at.x > camera.area.center().x { end.x - wide } else { end.x };
        let place = |text: &Arc<eframe::egui::Galley>, bottom: f32| -> Pos2 {
            let x = if at.x > camera.area.center().x { left + wide - text.size().x } else { left };
            pos2(x, bottom - text.size().y)
        };
        let (a, b) = (place(&name, end.y - 4.0), place(&number, end.y - 20.0));
        painter.galley(a, name, p.ink);
        painter.galley(b, number, p.ink);
    }

    /// The marks of the columns: the place, in columns, and the text.
    pub fn marks(&self, columns: usize, count: usize) -> Vec<(f32, String)> {
        match &self.columns {
            Columns::Months { first, .. } => {
                let every = month_step(columns as i64, count);
                let months = (0..columns).map(|c| (c, first + c as i64));
                let mark = |(c, month): (usize, i64)| {
                    let is_first_of_year = month % 12 == 0;
                    let text = if is_first_of_year || c == 0 {
                        month_name(month)
                    } else {
                        month_short(month).into()
                    };
                    (c as f32 + 0.5, text)
                };
                months.filter(|(_, month)| month % every == 0).map(mark).collect()
            }
            Columns::Steps { start, step, path } => {
                let every = (columns / count.clamp(1, 9)).max(1);
                let mark = |c: usize| {
                    let text = short(start + step * c as f64);
                    (c as f32, if c == 0 { format!("{path} {text}") } else { text })
                };
                (0..=columns).step_by(every).map(mark).collect()
            }
        }
    }
}

/// The nearest camera that sees the full grid from each side, and leaves room for the names.
///
/// The distance is the same for each turn, so that the blocks keep their size while they turn.
fn fit(area: Rect, half: [f32; 3]) -> Camera {
    let room = Rect::from_min_max(area.min + vec2(84.0, 58.0), area.max - vec2(64.0, 40.0));
    let target = [0.0, half[1] * 0.42, 0.0];
    let fits = |distance: f32| {
        [TURN.0, START.x, TURN.1].into_iter().all(|turn| {
            let camera = Camera { turn, tilt: START.y, distance, target, area, lens: 0.13 };
            (0..8).all(|i| {
                let side = |bit: usize| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
                let corner =
                    [side(0) * half[0], (side(1) + 1.0) / 2.0 * half[1], side(2) * half[2]];
                room.contains(camera.project(corner).0)
            })
        })
    };
    let (mut near, mut far) = (4.0, 60.0);
    for _ in 0..20 {
        let middle = (near + far) / 2.0;
        if fits(middle) { far = middle } else { near = middle }
    }
    Camera { turn: START.x, tilt: START.y, distance: far, target, area, lens: 0.13 }
}

/// Items sold in the demo shop for each month of 2025 and 2026, for five categories.
const DEMO: [[u16; 23]; 5] = [
    [
        865, 689, 980, 1041, 1159, 1134, 1049, 1008, 1191, 1349, 1903, 2352, 1179, 943, 1361, 1461,
        1747, 1637, 1472, 1451, 1618, 1966, 2658,
    ],
    [
        793, 707, 968, 988, 1096, 1054, 947, 981, 1243, 1441, 1931, 2244, 1153, 1061, 1424, 1318,
        1527, 1630, 1374, 1246, 1724, 1850, 2463,
    ],
    [
        677, 646, 892, 1000, 1180, 999, 930, 957, 1154, 1251, 1629, 2135, 937, 903, 1198, 1321,
        1489, 1407, 1183, 1226, 1445, 1649, 2167,
    ],
    [
        691, 638, 786, 935, 925, 935, 885, 908, 1051, 1302, 1754, 2137, 977, 952, 1162, 1383, 1498,
        1374, 1302, 1113, 1375, 1754, 2222,
    ],
    [
        607, 551, 744, 805, 880, 910, 745, 803, 973, 1168, 1474, 1764, 879, 796, 983, 1171, 1275,
        1201, 1092, 1150, 1257, 1558, 1955,
    ],
];

/// The stage of the start screen: the demo shop, in the lower part of the window.
pub fn show_demo(ui: &Ui, area: Rect, done: &Arc<AtomicU32>) {
    let grow = appear(ui.ctx(), Id::unique("demo stage"), 1.6);
    let p = palette(ui);
    let (rows, columns) = (DEMO.len(), DEMO[0].len());
    let max = f32::from(DEMO[0][columns - 1]);
    let cell = |i: usize| {
        let (row, column) = (i / columns, i % columns);
        let part = f32::from(DEMO[row][column]) / max;
        let late = column as f32 / columns as f32 * 0.5;
        let up = (grow * 1.5 - late).clamp(0.0, 1.0).powi(2);
        let glow = if part == 1.0 { up } else { 0.0 };
        [part * part * up, part * part, glow, 0.0]
    };
    let half = [2.6, 0.9, 0.9];
    // The blocks go out of the picture on both sides.
    let target = [-0.1, 0.55, 0.0];
    let camera = Camera { turn: 0.30, tilt: 0.30, distance: 9.0, target, area, lens: 0.13 };
    let scene = Scene {
        columns,
        rows,
        half,
        cells: (0..rows * columns).map(cell).collect(),
        camera,
        scale: 0.0,
        is_dark: p.is_dark,
        colors: [p.scale[0], p.scale[1], p.hot],
    };
    stage::paint(ui.painter(), scene, None, done);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]
    use super::*;
    use lobster_core::Database;

    /// A click on a block must open the records that the block counts.
    fn check_blocks(snapshot: &Snapshot, table: &Table, agg: &str) {
        for row in 0..table.names.len() {
            for column in [0, table.values[0].len() / 2, table.values[0].len() - 1] {
                let filter = table.filter(row, column);
                let query = format!("{} | where {filter} | agg n = {agg}", table.collection);
                let found = run(snapshot, &query).unwrap();
                let value = found.rows[0][0].as_f64().unwrap_or(0.0);
                let shown = table.values[row][column];
                assert!((value - shown).abs() < 0.01, "{filter}: {value} is not {shown}");
            }
        }
    }

    #[test]
    fn a_block_is_the_sum_of_its_records() {
        let path = std::env::temp_dir().join(format!("relief-{}.lobster", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let db = Database::create(&path).unwrap();
        lobster_import::demo::fill(&db).unwrap();
        let snapshot = db.read().unwrap();
        let schema = |name: &str| snapshot.catalog().collection(name).unwrap();
        let sum = Measure::Sum("quantity".into());
        let by_month = select(&snapshot, schema("items"), &sum).unwrap();
        assert!(matches!(by_month.columns, Columns::Months { .. }));
        assert_eq!(by_month.row_path, "product.category");
        check_blocks(&snapshot, &by_month, "sum(quantity)");
        let by_price = select(&snapshot, schema("products"), &Measure::Count).unwrap();
        assert!(matches!(by_price.columns, Columns::Steps { .. }));
        check_blocks(&snapshot, &by_price, "count()");
        drop(snapshot);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }
}
