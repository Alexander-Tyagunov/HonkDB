//! The 3D view: each record is a point, and a change moves each point to its new place.

use std::sync::Arc;

use eframe::egui::{
    Align, Align2, ComboBox, CursorIcon, FontId, Id, Layout as UiLayout, Rect, Response, Sense,
    TextFormat, Ui, UiBuilder, pos2, text::LayoutJob, vec2,
};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, Database, Date, ID, QueryOptions, Snapshot, Type, Value};

use crate::app::Action;
use crate::charts::{categories, or_empty};
use crate::files;
use crate::grid::{self, record_name, with_separators};
use crate::layout::{self, Axis, Data, Layout, Shape, View, random, ring_axes};
use crate::scale::exact;
use crate::scene::{self, Camera, Frame, Model, Vec3};
use crate::share::{self, Picture};
use crate::shot;
use crate::task::{Task, finished};
use crate::theme::{Palette, is_motion_reduced, note, palette, strong, title};
use crate::ui::{chip, floating, icon_button, tabs};

/// A cloud of more points than this hides its inside.
const CLOUD: u64 = 5_000;
/// Above this number, one point is more than one record.
const MAX_POINTS: usize = 150_000;
/// The groups with a color of their own. More colors are not different enough for all eyes.
const COLORS: usize = 3;
/// A field with more values than this has no use as a color.
const MAX_GROUPS: usize = 40;
const MOVE_SECONDS: f64 = 1.1;
/// The same number is in the shader.
const STAGGER: f32 = 0.45;

pub struct Space {
    collection: String,
    options: Vec<Axis>,
    axes: [Axis; 3],
    colors: Vec<String>,
    color: Option<String>,
    layout: Layout,
    data: Data,
    shape: Option<Shape>,
    model: Arc<Model>,
    /// The signs of the far walls, and the theme, that the lines are for.
    drawn_for: ([f32; 2], bool),
    changed_at: Option<f64>,
    loading: Option<Task<Option<Data>>>,
    /// Where the camera is, and where it goes.
    now: View,
    goal: View,
    group: Option<usize>,
    pointed: Option<usize>,
}

impl Space {
    /// Returns `None` when the collection has no number and no date.
    pub fn new(snapshot: &Snapshot, schema: &Collection) -> Option<Self> {
        let options = axis_options(snapshot, schema);
        let axes = first_axes(&options)?;
        let count = snapshot.count(schema).unwrap_or_default();
        if count == 0 {
            return None;
        }
        let mut colors = categories(snapshot, schema);
        colors.retain(|path| {
            let query = format!("{} | group {path} | agg count()", schema.name);
            let options = QueryOptions { max_rows: MAX_GROUPS + 1, ..QueryOptions::default() };
            let groups = snapshot.query(&query, &options).map_or(0, |r| r.rows.len());
            (2..=MAX_GROUPS).contains(&groups)
        });
        // Many points in space hide each other. As stacks, all of them can be seen and counted.
        // A stack is a count, so it needs only one field.
        let is_space = options.len() > 2 && count <= CLOUD;
        let layout = if is_space { Layout::Space } else { Layout::Stacks };
        let goal = layout.view();
        Some(Self {
            collection: schema.name.clone(),
            options,
            axes,
            color: colors.first().cloned(),
            colors,
            layout,
            data: Data::default(),
            shape: None,
            model: Arc::default(),
            drawn_for: ([0.0; 2], false),
            changed_at: None,
            loading: None,
            now: [goal[0] - 0.5, goal[1] + 0.25, goal[2] * 1.25],
            goal,
            group: None,
            pointed: None,
        })
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.changed_at.is_some() && self.loading.is_none()
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        let area = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        let now = ui.input(|i| i.time);
        self.turn(ui, &response);
        let camera = Camera {
            turn: self.now[0],
            tilt: self.now[1],
            distance: self.now[2],
            target: [0.0, -0.08, 0.0],
            area,
            lens: Camera::LENS,
        };
        let mut action = self.point_at(ui, &response, &camera, now, snapshot);
        self.draw(ui, area, camera, now);
        // A picture has the legend and not the controls.
        let is_picture = shot::is_of(ui.ctx(), self.picture_id());
        let (moved, reload) =
            if is_picture { (false, false) } else { self.show_controls(ui, area, &mut action) };
        self.show_legend(ui, area);
        if reload || (self.changed_at.is_none() && self.loading.is_none()) {
            let (db, query) = (db.clone(), self.query());
            let dates = [0, 1, 2].map(|i| self.axes[i].is_date);
            self.loading = Some(Task::start(ui.ctx(), move || load(&db, &query, dates)));
        }
        if let Some(data) = finished(&mut self.loading) {
            let before = self.places(now);
            self.data = data.unwrap_or_default();
            self.group = None;
            self.pointed = None;
            self.start(ui, &before, now);
        } else if moved {
            let before = self.places(now);
            self.goal = self.layout.view();
            self.start(ui, &before, now);
        }
        action
    }

    /// Turns with a drag, and goes nearer with the wheel or a pinch.
    fn turn(&mut self, ui: &Ui, response: &Response) {
        let drag = response.drag_delta();
        self.goal[0] -= drag.x * 0.007;
        self.goal[1] = (self.goal[1] + drag.y * 0.006).clamp(-0.05, 1.5);
        if response.hovered() {
            let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let zoom = (wheel * 0.0025).exp() * pinch;
            self.goal[2] = (self.goal[2] / zoom).clamp(2.2, 14.0);
        }
        let seconds = ui.input(|i| i.stable_dt).min(0.05);
        // A drag follows the hand, and a new layout takes the time of its points.
        let speed = if response.dragged() { 0.03 } else { 0.18 };
        let step = if is_motion_reduced(ui.ctx()) { 1.0 } else { 1.0 - (-seconds / speed).exp() };
        for (now, goal) in self.now.iter_mut().zip(self.goal) {
            *now += (goal - *now) * step;
            if (goal - *now).abs() < 0.0005 {
                *now = goal;
            }
        }
        if self.now != self.goal {
            shot::wait(ui.ctx());
            ui.ctx().request_repaint();
        }
    }

    fn progress(&self, now: f64) -> f32 {
        self.changed_at.map_or(1.0, |start| ((now - start) / MOVE_SECONDS).clamp(0.0, 1.0) as f32)
    }

    fn places(&self, now: f64) -> Vec<Vec3> {
        let progress = self.progress(now);
        self.model.points.iter().map(|point| morph(point, progress)).collect()
    }

    /// Starts the movement from `before` to the places of the layout.
    fn start(&mut self, ui: &Ui, before: &[Vec3], now: f64) {
        let p = palette(ui);
        let far = self.far();
        let shape = layout::build(&self.data, &self.axes, self.layout, far, p);
        let point = |(i, end): (usize, &Vec3)| {
            // New points come up from the floor.
            let start = before.get(i).copied().unwrap_or([end[0], -layout::HALF[1], end[2]]);
            let group = f32::from(self.data.groups[i]);
            [start[0], start[1], start[2], end[0], end[1], end[2], group, random(i)]
        };
        let points = shape.places.iter().enumerate().map(point).collect();
        self.upload(ui, points, shape.lines.clone());
        self.shape = Some(shape);
        self.drawn_for = (far, p.is_dark);
        let is_quick = is_motion_reduced(ui.ctx());
        self.changed_at = Some(if is_quick { now - MOVE_SECONDS } else { now });
    }

    fn upload(&mut self, ui: &Ui, points: Vec<[f32; 8]>, lines: Vec<[f32; 10]>) {
        // The number is new for all views, because they share one place on the chip.
        let id = Id::unique("scene version");
        let version = ui.ctx().data_mut(|d| {
            let version: &mut u64 = d.get_temp_mut_or_default(id);
            *version += 1;
            *version
        });
        self.model = Arc::new(Model { version, points, lines });
    }

    /// The signs of the two walls behind the points.
    fn far(&self) -> [f32; 2] {
        let sign = |v: f32| if v >= 0.0 { -1.0 } else { 1.0 };
        [sign(self.now[0].sin()), sign(self.now[0].cos())]
    }

    fn draw(&mut self, ui: &mut Ui, area: Rect, camera: Camera, now: f64) {
        let p = palette(ui);
        let progress = self.progress(now);
        if progress < 1.0 {
            shot::wait(ui.ctx());
            ui.ctx().request_repaint();
        }
        let wanted = (self.far(), p.is_dark);
        if self.shape.is_some() && self.drawn_for != wanted {
            // Only the walls change. The points keep their movement.
            let shape = layout::build(&self.data, &self.axes, self.layout, wanted.0, p);
            let mut points = self.model.points.clone();
            for (point, end) in points.iter_mut().zip(&shape.places) {
                point[3..6].copy_from_slice(end);
            }
            self.upload(ui, points, shape.lines.clone());
            self.shape = Some(shape);
            self.drawn_for = wanted;
        }
        let Some(shape) = &self.shape else {
            ui.put(area, eframe::egui::Spinner::new());
            return;
        };
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let frame = Frame {
            camera,
            progress,
            radius: shape.radius,
            floor: -layout::HALF[1],
            floor_light: shape.floor_light,
            group: self.group,
            pointed: self.pointed,
            is_dark: p.is_dark,
            fog: p.base,
            colors: [p.series[0], p.series[1], p.series[2], p.muted],
        };
        scene::paint(&painter, area, &self.model, frame);
        // The names come first. A number that touches a name is not shown.
        let mut names: Vec<Rect> = Vec::new();
        let (first, then): (Vec<_>, Vec<_>) = shape.labels.iter().partition(|l| l.is_name);
        for label in first.into_iter().chain(then) {
            let (at, _) = camera.project(label.at);
            let (font, ink) = if label.is_name {
                (FontId::new(13.0, strong()), p.ink)
            } else {
                (FontId::proportional(11.5), p.muted)
            };
            let ink = ink.gamma_multiply(progress);
            let text = painter.layout_no_wrap(label.text.clone(), font, ink);
            let place = Align2::CENTER_CENTER.anchor_size(at, text.size());
            // A label at the edge moves in, so that it is not cut.
            let left = place.left().min(area.right() - 6.0 - place.width()).max(area.left() + 6.0);
            let place = place.translate(vec2(left - place.left(), 0.0));
            if label.is_name {
                names.push(place);
            } else if names.iter().any(|name| name.intersects(place)) {
                continue;
            }
            // A soft plate keeps the text readable over points.
            painter.rect_filled(
                place.expand2(vec2(4.0, 1.0)),
                4.0,
                p.base.gamma_multiply(0.62 * progress),
            );
            painter.galley(place.min, text, ink);
        }
    }

    /// Finds the record under the pointer and shows it. A click opens it.
    fn point_at(
        &mut self,
        ui: &Ui,
        response: &Response,
        camera: &Camera,
        now: f64,
        snapshot: &Snapshot,
    ) -> Option<Action> {
        self.pointed = None;
        let radius = self.shape.as_ref()?.radius;
        let pointer = response.hover_pos().filter(|_| !response.dragged())?;
        let progress = self.progress(now);
        let mut nearest = f32::MAX;
        for (i, point) in self.model.points.iter().enumerate() {
            if self.group.is_some_and(|g| g != usize::from(self.data.groups[i])) {
                continue;
            }
            let (at, depth) = camera.project(morph(point, progress));
            // A small point is easier to hit than it looks.
            let reach = camera.size_at(radius, depth).max(4.0);
            if depth < nearest && at.distance_sq(pointer) < reach * reach {
                nearest = depth;
                self.pointed = Some(i);
            }
        }
        let i = self.pointed?;
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let id = self.data.ids[i];
        response.clone().on_hover_ui_at_pointer(|ui| {
            let p = palette(ui);
            ui.label(title(record_name(snapshot, &self.collection, id as i64), 14.0));
            let axes = self.axes.iter().zip(self.data.values[i]);
            for (axis, value) in axes.filter(|(axis, _)| axis.path != ID) {
                ui.horizontal(|ui| {
                    ui.label(note(&axis.path, p));
                    ui.label(value_text(axis, value));
                });
            }
            if let Some(color) = &self.color {
                ui.horizontal(|ui| {
                    ui.label(note(color, p));
                    ui.label(or_empty(&self.data.names[usize::from(self.data.groups[i])]));
                });
            }
        });
        let collection = self.collection.clone();
        response.clicked().then_some(Action::ShowRecord { collection, id })
    }

    /// The name of this view for a picture.
    pub fn picture_id(&self) -> Id {
        share::picture_id("records", &self.collection)
    }

    fn picture(&self) -> Picture {
        let axes: Vec<_> =
            self.axes.iter().enumerate().filter(|(i, _)| self.has_axis(*i)).collect();
        let points = files::of_points(&self.data, &axes, self.color.as_deref(), self.group);
        let title = format!("Records of {}", self.collection);
        Picture { id: self.picture_id(), title, data: share::Data::Points(points) }
    }

    /// Returns `true` when the layout shows the axis.
    fn has_axis(&self, i: usize) -> bool {
        match self.layout {
            Layout::Space => true,
            Layout::Stacks => i == 0,
            Layout::Flat => i < 2,
            Layout::Ring => ring_axes(&self.axes).is_some_and(|(a, b)| i == a || i == b),
        }
    }

    /// Returns two answers: the layout changed, and the data must load again.
    fn show_controls(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        action: &mut Option<Action>,
    ) -> (bool, bool) {
        let (mut moved, mut reload) = (false, false);
        let place = Rect::from_min_max(area.min + vec2(14.0, 14.0), area.max - vec2(100.0, 14.0));
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            floating(ui, |ui| {
                // Each layout is there only when the collection has enough fields for it.
                let mut options = vec![(Layout::Stacks, icon::CHART_BAR, "Stacks")];
                if self.options.len() > 2 {
                    options.push((Layout::Space, icon::CUBE, "Space"));
                }
                if self.options.len() > 1 {
                    options.push((Layout::Flat, icon::CHART_SCATTER, "Plane"));
                }
                if ring_axes(&self.axes).is_some() {
                    options.push((Layout::Ring, icon::SPIRAL, "Year"));
                } else if self.layout == Layout::Ring {
                    self.layout = Layout::Stacks;
                    moved = true;
                }
                if options.len() > 1 {
                    moved |= tabs(ui, "layout", &options, &mut self.layout);
                }
                ui.horizontal_wrapped(|ui| reload = self.show_pickers(ui));
            });
        });
        let corner =
            Rect::from_min_size(pos2(area.right() - 86.0, area.top() + 14.0), vec2(72.0, 32.0));
        ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
            ui.with_layout(UiLayout::right_to_left(Align::Min), |ui| {
                if icon_button(ui, icon::ARROWS_IN, "Back to the first view").clicked() {
                    // The short way round.
                    let turns = std::f32::consts::TAU;
                    self.now[0] = (self.now[0] + turns / 2.0).rem_euclid(turns) - turns / 2.0;
                    self.goal = self.layout.view();
                }
                if !self.data.ids.is_empty()
                    && icon_button(ui, icon::EXPORT, "Export this chart").clicked()
                {
                    *action = Some(Action::Share(Box::new(self.picture())));
                }
            });
        });
        (moved, reload)
    }

    /// Returns `true` when the user changed an axis or the color.
    fn show_pickers(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let p = palette(ui);
        for (i, name) in ["Across", "Up", "Deep"].into_iter().enumerate() {
            // A layout shows only the axes that it uses.
            if !self.has_axis(i) {
                continue;
            }
            let axis = &mut self.axes[i];
            let text = named(name, &axis.path, p);
            let picker = ComboBox::from_id_salt(("axis", i)).selected_text(text);
            picker.show_ui(ui, |ui| {
                for option in &self.options {
                    changed |= ui.selectable_value(axis, option.clone(), &option.path).changed();
                }
            });
        }
        if let Some(color) = &mut self.color {
            let text = named("Color", color, p);
            ComboBox::from_id_salt("color").selected_text(text).show_ui(ui, |ui| {
                for path in &self.colors {
                    changed |= ui.selectable_value(color, path.clone(), path).changed();
                }
            });
        }
        changed
    }

    fn show_legend(&mut self, ui: &mut Ui, area: Rect) {
        if self.data.ids.is_empty() {
            return;
        }
        let p = palette(ui);
        let place = Rect::from_min_max(
            pos2(area.left() + 14.0, area.bottom() - 60.0),
            area.max - vec2(14.0, 14.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            floating(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, name) in self.data.names.iter().enumerate().take(COLORS + 1) {
                        if self.color.is_none() {
                            break;
                        }
                        let color = if i < COLORS { p.series[i] } else { p.muted };
                        let on = self.group.is_none_or(|g| g == i);
                        if chip(ui, color, or_empty(name), on).clicked() {
                            self.group = if self.group == Some(i) { None } else { Some(i) };
                        }
                    }
                    ui.label(note(self.summary(), p));
                });
            });
        });
    }

    fn summary(&self) -> String {
        let count = with_separators(&self.data.ids.len().to_string());
        let mut text = match self.data.step {
            0 | 1 => format!("{count} records, one point each"),
            step => format!("{count} points, one for every {step} records"),
        };
        if self.data.skipped > 0 {
            let skipped = with_separators(&self.data.skipped.to_string());
            text += &format!(". {skipped} have an empty value and are not here");
        }
        text
    }

    fn query(&self) -> String {
        let [x, y, z] = [0, 1, 2].map(|i| &self.axes[i].path);
        let color = self.color.as_ref().map(|c| format!(", c = {c}")).unwrap_or_default();
        format!("{} | select r = {ID}, x = {x}, y = {y}, z = {z}{color}", self.collection)
    }
}

/// The place of a point during a movement. The shader has the same rule.
fn morph(point: &[f32; 8], progress: f32) -> Vec3 {
    let t = (progress * (1.0 + STAGGER) - point[7] * STAGGER).clamp(0.0, 1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    [0, 1, 2].map(|i| point[i] + (point[i + 3] - point[i]) * eased)
}

/// The text of a picker: what it changes, and its value.
pub fn named(name: &str, value: &str, p: &Palette) -> LayoutJob {
    let font = FontId::proportional(13.5);
    let mut job = LayoutJob::default();
    job.append(name, 0.0, TextFormat::simple(font.clone(), p.muted));
    job.append(value, 8.0, TextFormat::simple(font, p.ink));
    job
}

fn value_text(axis: &Axis, value: f64) -> String {
    if axis.is_date {
        return Date::from_days(value as i64).map(|d| d.to_string()).unwrap_or_default();
    }
    exact(value)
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
    options
}

/// Puts a date across and a number up when it can. With fewer than three fields, the id takes a
/// free place, and no layout shows it.
fn first_axes(options: &[Axis]) -> Option<[Axis; 3]> {
    if options.is_empty() {
        return None;
    }
    let across = options.iter().position(|a| a.is_date).unwrap_or(0);
    let others = || (0..options.len()).filter(move |i| *i != across);
    let up = others().find(|i| !options[*i].is_date).or_else(|| others().next());
    let deep = others().find(|i| Some(*i) != up);
    let axis = |i: Option<usize>| {
        i.map_or_else(|| Axis { path: ID.into(), is_date: false }, |i| options[i].clone())
    };
    Some([axis(Some(across)), axis(up), axis(deep)])
}

fn load(db: &Database, query: &str, dates: [bool; 3]) -> Option<Data> {
    let zone = db.read().ok()?.catalog().zone().ok()?;
    let rows = db.query(query, &QueryOptions::default()).ok()?.rows;
    let number = |i: usize, value: &Value<'_>| match value {
        Value::Date(date) if dates[i] => Some(f64::from(date.days())),
        Value::Timestamp(time) if dates[i] => Some(f64::from(zone.date(*time).days())),
        value => value.as_f64().filter(|v| v.is_finite()),
    };
    let mut data = Data { step: rows.len().div_ceil(MAX_POINTS).max(1), ..Data::default() };
    let mut names: Vec<(String, usize)> = Vec::new();
    let mut found = Vec::new();
    for row in rows.iter().step_by(data.step) {
        let (Some(id), Some(x), Some(y), Some(z)) =
            (row[0].as_f64(), number(0, &row[1]), number(1, &row[2]), number(2, &row[3]))
        else {
            data.skipped += data.step;
            continue;
        };
        data.ids.push(id as u64);
        data.values.push([x, y, z]);
        let name = row.get(4).map(|name| grid::text(name, zone)).unwrap_or_default();
        let at = names.iter().position(|(n, _)| *n == name).unwrap_or_else(|| {
            names.push((name, 0));
            names.len() - 1
        });
        names[at].1 += 1;
        found.push(at);
    }
    // The largest groups get the colors. The name decides between equal sizes.
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|a, b| names[*b].1.cmp(&names[*a].1).then(names[*a].0.cmp(&names[*b].0)));
    let mut rank = vec![0_u8; names.len()];
    for (place, i) in order.iter().enumerate() {
        rank[*i] = place.min(COLORS) as u8;
    }
    data.groups = found.into_iter().map(|i| rank[i]).collect();
    data.names = order.iter().take(COLORS + 1).map(|i| names[*i].0.clone()).collect();
    if names.len() > COLORS + 1 {
        data.names[COLORS] = format!("{} others", names.len() - COLORS);
    }
    for i in 0..3 {
        let values = data.values.iter().map(|v| v[i]);
        let range = values.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        data.ranges[i] = if range.0 <= range.1 { range } else { (0.0, 0.0) };
    }
    Some(data)
}
