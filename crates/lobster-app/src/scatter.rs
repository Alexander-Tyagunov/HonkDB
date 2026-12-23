//! Records as points in 3D. A change of an axis moves each point to its new place.

use std::ops::RangeInclusive;

use eframe::egui::{
    Align2, Color32, ComboBox, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
    pos2, vec2,
};
use lobster_core::{Collection, Database, Date, ID, QueryOptions, Snapshot, Type, Value};

use crate::charts::{categories, or_empty, short};
use crate::grid::{self, with_separators};
use crate::task::{Task, finished};
use crate::theme::{Palette, palette, strong, title};

/// More points hide each other.
const MAX_POINTS: usize = 6000;
/// The other categories share the last color.
const MAX_COLORS: usize = 6;
const HEIGHT: f32 = 460.0;
const MOVE_SECONDS: f64 = 0.9;

type Point = [f32; 3];

/// A field for an axis, also through one link.
#[derive(Clone, PartialEq, Eq)]
struct Axis {
    path: String,
    is_date: bool,
}

pub struct Scatter {
    collection: String,
    options: Vec<Axis>,
    axes: [Axis; 3],
    colors: Vec<String>,
    color: Option<String>,
    cloud: Cloud,
    /// The places before the last change.
    before: Vec<Point>,
    changed_at: Option<f64>,
    loading: Option<Task<Option<Cloud>>>,
    turn: f32,
    tilt: f32,
}

/// The points of one selection of axes, from -1 to 1.
#[derive(Default)]
struct Cloud {
    points: Vec<Point>,
    /// The position in `names` of each point.
    groups: Vec<usize>,
    names: Vec<String>,
    ranges: Vec<RangeInclusive<f64>>,
}

impl Scatter {
    /// Returns `None` when the collection has less than three numbers or dates.
    pub fn new(snapshot: &Snapshot, schema: &Collection) -> Option<Self> {
        let options = axis_options(snapshot, schema);
        let axes = first_axes(&options)?;
        let mut colors = categories(snapshot, schema);
        // A field with many values, such as a name, has no use as a color.
        colors.retain(|path| {
            let query = format!("{} | group {path} | agg count()", schema.name);
            let max_rows = MAX_COLORS * 2 + 1;
            let options = QueryOptions { max_rows, ..QueryOptions::default() };
            let groups = snapshot.query(&query, &options).map_or(0, |r| r.rows.len());
            (2..=MAX_COLORS * 2).contains(&groups)
        });
        Some(Self {
            collection: schema.name.clone(),
            options,
            axes,
            color: colors.first().cloned(),
            colors,
            cloud: Cloud::default(),
            before: Vec::new(),
            changed_at: None,
            loading: None,
            turn: 0.65,
            tilt: 0.42,
        })
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.changed_at.is_some() && self.loading.is_none()
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database) {
        ui.label(title("Records in 3D", 15.5));
        let is_first = self.changed_at.is_none() && self.loading.is_none();
        if self.show_pickers(ui) || is_first {
            let (db, query) = (db.clone(), self.query());
            let dates = [0, 1, 2].map(|i| self.axes[i].is_date);
            self.loading = Some(Task::start(ui.ctx(), move || load(&db, &query, dates)));
        }
        let now = ui.input(|i| i.time);
        if let Some(cloud) = finished(&mut self.loading) {
            self.before = self.places(now);
            self.cloud = cloud.unwrap_or_default();
            // New points come up from the floor.
            let known = self.before.len();
            let new = self.cloud.points.iter().skip(known).map(|p| [p[0], -1.0, p[2]]);
            self.before.extend(new);
            self.changed_at = Some(now);
        }
        self.draw(ui, now);
        self.show_legend(ui);
    }

    /// Returns `true` when the user changed an axis or the color.
    fn show_pickers(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for (i, name) in ["Across", "Up", "Deep"].into_iter().enumerate() {
                ui.label(name);
                let axis = &mut self.axes[i];
                let picker = ComboBox::from_id_salt(("axis", i)).selected_text(axis.path.clone());
                picker.show_ui(ui, |ui| {
                    for option in &self.options {
                        changed |=
                            ui.selectable_value(axis, option.clone(), &option.path).changed();
                    }
                });
            }
            if let Some(color) = &mut self.color {
                ui.label("Color");
                ComboBox::from_id_salt("color").selected_text(color.clone()).show_ui(ui, |ui| {
                    for path in &self.colors {
                        changed |= ui.selectable_value(color, path.clone(), path).changed();
                    }
                });
            }
        });
        changed
    }

    fn query(&self) -> String {
        let [x, y, z] = [0, 1, 2].map(|i| &self.axes[i].path);
        let color = self.color.as_ref().map(|c| format!(", c = {c}")).unwrap_or_default();
        format!("{} | select x = {x}, y = {y}, z = {z}{color}", self.collection)
    }

    /// The part of the movement that is done, from 0 to 1.
    fn progress(&self, now: f64) -> f32 {
        let Some(start) = self.changed_at else { return 1.0 };
        let t = ((now - start) / MOVE_SECONDS).clamp(0.0, 1.0) as f32;
        // Slow at the start and at the end.
        t * t * (3.0 - 2.0 * t)
    }

    fn places(&self, now: f64) -> Vec<Point> {
        let t = self.progress(now);
        let step =
            |(to, from): (&Point, &Point)| [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * t);
        self.cloud.points.iter().zip(&self.before).map(step).collect()
    }

    fn draw(&mut self, ui: &mut Ui, now: f64) {
        let p = palette(ui);
        let size = vec2(ui.available_width(), HEIGHT);
        let (area, response) = ui.allocate_exact_size(size, Sense::drag());
        let drag = response.drag_delta();
        self.turn += drag.x * 0.008;
        self.tilt = (self.tilt + drag.y * 0.008).clamp(-0.2, 1.4);
        if self.progress(now) < 1.0 {
            ui.ctx().request_repaint();
        }
        let camera = Camera::new(area, self.turn, self.tilt);
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        self.draw_box(&painter, &camera, p);

        let places = self.places(now);
        let mut dots: Vec<(Pos2, f32, usize)> = Vec::with_capacity(places.len());
        for (point, group) in places.into_iter().zip(&self.cloud.groups) {
            let (at, depth) = camera.project(point);
            dots.push((at, depth, *group));
        }
        // Far points first, so that near points cover them.
        dots.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let mut mesh = Mesh::default();
        for (at, depth, group) in dots {
            let near = (1.0 - (depth + 1.7) / 3.4).clamp(0.0, 1.0);
            let color = p.series[group.min(MAX_COLORS - 1)].gamma_multiply(0.45 + 0.5 * near);
            add_dot(&mut mesh, at, 1.5 + 1.7 * near, color);
        }
        painter.add(Shape::mesh(mesh));
        self.draw_names(&painter, &camera, p);
    }

    /// The floor and the three axes.
    fn draw_box(&self, painter: &Painter, camera: &Camera, p: &Palette) {
        let at = |point: Point| camera.project(point).0;
        let floor = [[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0]];
        let fill = p.panel.gamma_multiply(0.6);
        painter.add(Shape::convex_polygon(floor.map(at).to_vec(), fill, Stroke::new(1.0, p.line)));
        for i in 0..3 {
            let on_axis = |place: f32| {
                let mut point = [-1.0; 3];
                point[i] = place;
                at(point)
            };
            painter.line_segment([on_axis(-1.0), on_axis(1.0)], Stroke::new(1.5, p.muted));
        }
    }

    /// The name and the range of each axis. The height has them at its top, and the others at the
    /// nearer of their two floor edges, so that the points do not cover them.
    fn draw_names(&self, painter: &Painter, camera: &Camera, p: &Palette) {
        for (i, axis) in self.axes.iter().enumerate() {
            let edge = if i == 1 {
                camera.project([-1.0, 1.0, -1.0]).0
            } else {
                let middle = |side: f32| {
                    let point = if i == 0 { [0.0, -1.0, side] } else { [side, -1.0, 0.0] };
                    camera.project(point).0
                };
                let (a, b) = (middle(-1.0), middle(1.0));
                if a.y > b.y { a } else { b }
            };
            let at = edge + (edge - camera.center).normalized() * if i == 1 { 26.0 } else { 58.0 };
            let name = FontId::new(13.5, strong());
            painter.text(at, Align2::CENTER_BOTTOM, &axis.path, name, p.ink);
            let Some(range) = self.cloud.ranges.get(i) else { continue };
            let range = format!("{} to {}", axis.label(*range.start()), axis.label(*range.end()));
            painter.text(at, Align2::CENTER_TOP, range, FontId::proportional(12.0), p.muted);
        }
    }

    fn show_legend(&self, ui: &mut Ui) {
        let p = palette(ui);
        ui.horizontal_wrapped(|ui| {
            for (i, name) in self.cloud.names.iter().enumerate().take(MAX_COLORS) {
                let is_rest = i == MAX_COLORS - 1 && self.cloud.names.len() > MAX_COLORS;
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, p.series[i]);
                ui.label(if is_rest { "Other" } else { or_empty(name) });
                ui.add_space(8.0);
            }
            let count = with_separators(&self.cloud.points.len().to_string());
            ui.colored_label(p.muted, format!("{count} records. Drag to turn."));
        });
    }
}

impl Axis {
    fn label(&self, value: f64) -> String {
        if self.is_date {
            return Date::from_days(value as i64).map(|d| d.to_string()).unwrap_or_default();
        }
        short(value)
    }
}

/// Looks at the middle of the box from a small distance.
struct Camera {
    center: Pos2,
    scale: f32,
    turn: (f32, f32),
    tilt: (f32, f32),
}

impl Camera {
    fn new(area: Rect, turn: f32, tilt: f32) -> Self {
        let scale = area.height().min(area.width() * 0.75) * 0.27;
        Self { center: area.center(), scale, turn: turn.sin_cos(), tilt: tilt.sin_cos() }
    }

    /// Returns the place on the screen and the distance.
    fn project(&self, [x, y, z]: Point) -> (Pos2, f32) {
        const DISTANCE: f32 = 6.0;
        let (sin, cos) = self.turn;
        let (x, z) = (x * cos + z * sin, z * cos - x * sin);
        let (sin, cos) = self.tilt;
        let (y, z) = (y * cos + z * sin, z * cos - y * sin);
        let size = self.scale * DISTANCE / (DISTANCE + z);
        // The screen counts from top to bottom.
        (pos2(self.center.x + x * size, self.center.y - y * size), z)
    }
}

fn add_dot(mesh: &mut Mesh, at: Pos2, radius: f32, color: Color32) {
    const SIDES: u32 = 7;
    let first = mesh.vertices.len() as u32;
    for side in 0..SIDES {
        let angle = std::f32::consts::TAU * side as f32 / SIDES as f32;
        mesh.colored_vertex(at + radius * Vec2::angled(angle), color);
    }
    for side in 1..SIDES - 1 {
        mesh.add_triangle(first, first + side, first + side + 1);
    }
}

fn axis_options(snapshot: &Snapshot, schema: &Collection) -> Vec<Axis> {
    let usable = |collection: &Collection, prefix: &str| -> Vec<Axis> {
        let axis = |field: &lobster_core::Field| {
            let is_date = matches!(field.ty, Type::Date | Type::Timestamp);
            let path = format!("{prefix}{}", field.name);
            (is_date || grid::is_number(&field.ty)).then_some(Axis { path, is_date })
        };
        collection.fields.iter().filter_map(axis).collect()
    };
    let mut options = usable(schema, "");
    for field in &schema.fields {
        if let Type::Link(target) = &field.ty
            && let Ok(target) = snapshot.catalog().collection(target)
        {
            options.extend(usable(target, &format!("{}.", field.name)));
        }
    }
    options.push(Axis { path: ID.into(), is_date: false });
    options
}

/// Puts a date across and a number up when it can.
fn first_axes(options: &[Axis]) -> Option<[Axis; 3]> {
    let across = options.iter().position(|a| a.is_date).unwrap_or(0);
    let up = (0..options.len()).find(|i| *i != across && !options[*i].is_date)?;
    let deep = (0..options.len()).find(|i| *i != across && *i != up)?;
    Some([across, up, deep].map(|i| options[i].clone()))
}

fn load(db: &Database, query: &str, dates: [bool; 3]) -> Option<Cloud> {
    let result = db.query(query, &QueryOptions::default()).ok()?;
    // The same records stay in the sample when an axis changes, so each point can move.
    let step = result.rows.len().div_ceil(MAX_POINTS).max(1);
    let mut cloud = Cloud::default();
    let mut raw: Vec<[f64; 3]> = Vec::new();
    for row in result.rows.iter().step_by(step) {
        raw.push([0, 1, 2].map(|i| match &row[i] {
            Value::Date(date) if dates[i] => f64::from(date.days()),
            Value::Timestamp(time) if dates[i] => f64::from(time.date().days()),
            value => value.as_f64().unwrap_or(f64::NAN),
        }));
        let group = row.get(3).map(grid::text).map_or(0, |name| {
            cloud.names.iter().position(|n| *n == name).unwrap_or_else(|| {
                cloud.names.push(name);
                cloud.names.len() - 1
            })
        });
        cloud.groups.push(group);
    }
    for i in 0..3 {
        let values = raw.iter().map(|r| r[i]).filter(|v| v.is_finite());
        let (min, max) = values.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        cloud.ranges.push(if min <= max { min..=max } else { 0.0..=0.0 });
    }
    let place = |value: f64, range: &RangeInclusive<f64>| {
        let size = (range.end() - range.start()).max(f64::EPSILON);
        // An empty value goes to the start of the axis.
        let part = if value.is_finite() { (value - range.start()) / size } else { 0.0 };
        (part * 2.0 - 1.0) as f32
    };
    cloud.points = raw.iter().map(|r| [0, 1, 2].map(|i| place(r[i], &cloud.ranges[i]))).collect();
    Some(cloud)
}
