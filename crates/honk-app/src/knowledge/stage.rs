//! The picture of the graph: the camera, the pointer and the key.

use eframe::egui::{EventFilter, Painter, PointerButton, Role};

use super::graph::Curve;
use super::*;

impl Knowledge {
    /// The picture is black in both themes, so all that lies on it uses the dark one.
    pub(super) fn show_stage(
        &mut self,
        ui: &mut Ui,
        graph: &Graph,
        snapshot: &Snapshot,
    ) -> Option<Action> {
        let area = ui.available_rect_before_wrap().expand2(vec2(12.0, 0.0));
        let dark = ui.ctx().style_of(eframe::egui::Theme::Dark).visuals.clone();
        let mut action = None;
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            let visuals: &mut Visuals = ui.visuals_mut();
            *visuals = dark;
            let response = ui.allocate_rect(area, Sense::click_and_drag());
            response.widget_info(|| {
                let count = graph.notes.len();
                let name =
                    format!("Graph of {count} notes. The list has the same notes as a table.");
                WidgetInfo::labeled(Role::Canvas, true, name)
            });
            ui.painter().rect_filled(area, 12.0, BLACK);
            self.turn(ui, &response);
            let camera = self.camera(ui, area);
            self.point_at(ui, &response, graph, &camera);
            self.light(ui, graph);
            self.draw(ui, camera, graph, snapshot);
            let place = Rect::from_min_size(area.min + Vec2::splat(14.0), vec2(WIDTH, 420.0));
            let panel = ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
                let panel = floating(ui, |ui| {
                    ui.set_width(WIDTH - 22.0);
                    self.show_search(ui, graph);
                    self.show_answer(ui, graph, snapshot);
                });
                panel.response.rect
            });
            self.panels = vec![panel.inner];
            self.show_key(ui, area, graph);
            let place = Rect::from_min_max(
                pos2(area.right() - WIDTH - 14.0, area.top() + 14.0),
                pos2(area.right() - 14.0, area.bottom() - 62.0),
            );
            action = self.show_selected(ui, place, graph, snapshot);
        });
        action
    }

    /// The middle of the picture is between the panels that lie on it.
    pub(super) fn camera(&self, ui: &Ui, area: Rect) -> Camera {
        let id = eframe::egui::Id::unique("knowledge middle");
        let right = if self.selected.is_some() { WIDTH / 2.0 } else { 0.0 };
        let left = if self.answer.is_some() { WIDTH / 2.0 } else { 0.0 };
        let aside = glide(ui.ctx(), id, right - left);
        let target = [self.now[3], self.now[4], self.now[5]];
        let [turn, tilt, distance, ..] = self.now;
        let camera = Camera { turn, tilt, distance, target, area, lens: Camera::LENS };
        let (right, ..) = camera.axes();
        let way = aside * distance * camera.lens * 2.0 / area.height().max(1.0);
        Camera { target: [0, 1, 2].map(|k| target[k] + right[k] * way), ..camera }
    }

    pub(super) fn turn(&mut self, ui: &Ui, response: &Response) {
        let drag = response.drag_delta();
        let is_moved =
            ui.input(|i| i.modifiers.shift) || response.dragged_by(PointerButton::Secondary);
        if is_moved {
            let camera = self.camera(ui, response.rect);
            let (right, up, _) = camera.axes();
            let scale = self.now[2] * camera.lens * 2.0 / response.rect.height().max(1.0);
            for k in 0..3 {
                let way = (up[k] * drag.y - right[k] * drag.x) * scale;
                self.goal[3 + k] = (self.goal[3 + k] + way).clamp(-2.0, 2.0);
            }
        } else {
            self.goal[0] -= drag.x * 0.007;
            self.goal[1] = (self.goal[1] + drag.y * 0.006).clamp(-1.5, 1.5);
        }
        if response.clicked() {
            response.request_focus();
        }
        if response.has_focus() {
            self.follow_keys(ui, response);
        }
        if response.hovered() {
            let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            self.goal[2] = (self.goal[2] / ((wheel * 0.0025).exp() * pinch)).clamp(0.12, 9.0);
        }
        let seconds = ui.input(|i| i.stable_dt).min(0.05);
        let speed = if response.dragged() { 0.03 } else { 0.24 };
        let step = if is_motion_reduced(ui.ctx()) { 1.0 } else { 1.0 - (-seconds / speed).exp() };
        for (now, goal) in self.now.iter_mut().zip(self.goal) {
            *now += (goal - *now) * step;
            if (goal - *now).abs() < 0.0004 {
                *now = goal;
            }
        }
        if self.now != self.goal {
            ui.ctx().request_repaint();
        }
    }

    /// The arrow keys turn the graph, plus and minus change the distance, and Escape ends a selection.
    fn follow_keys(&mut self, ui: &Ui, response: &Response) {
        let arrows =
            EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, arrows));
        let count = |key| ui.input(|i| i.num_presses(key)) as f32;
        self.goal[0] += (count(Key::ArrowLeft) - count(Key::ArrowRight)) * 0.2;
        let tilt = self.goal[1] + (count(Key::ArrowUp) - count(Key::ArrowDown)) * 0.15;
        self.goal[1] = tilt.clamp(-1.5, 1.5);
        let nearer = count(Key::Plus) + count(Key::Equals) - count(Key::Minus);
        self.goal[2] = (self.goal[2] * 0.8_f32.powf(nearer)).clamp(0.12, 9.0);
        if count(Key::Escape) > 0.0 {
            self.selected = None;
        }
    }

    pub(super) fn point_at(
        &mut self,
        ui: &Ui,
        response: &Response,
        graph: &Graph,
        camera: &Camera,
    ) {
        self.pointed = None;
        if let Some(pointer) = response.hover_pos().filter(|_| !response.dragged()) {
            // A name is easier to hit than its sphere, and it is the only way to a collection.
            let name = self.names.iter().find(|(place, _)| place.contains(pointer));
            self.pointed = name.map(|(_, node)| *node).filter(|node| *node < graph.nodes.len());
            let mut nearest = if self.pointed.is_some() { 0.0 } else { f32::MAX };
            for (i, node) in graph.nodes.iter().enumerate().skip(graph.first_note) {
                let (at, depth) = camera.project(node.at);
                let reach = camera.size_at(node.radius, depth).max(7.0);
                if depth > 0.06 && depth < nearest && at.distance_sq(pointer) < reach * reach {
                    nearest = depth;
                    self.pointed = Some(i);
                }
            }
        }
        if self.pointed.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.clicked() {
            self.select(graph, self.pointed);
        }
    }

    pub(super) fn draw(&mut self, ui: &Ui, camera: Camera, graph: &Graph, snapshot: &Snapshot) {
        let now = ui.input(|i| i.time);
        let gathered = self.gathered.map_or(1.0, |start| (now - start) / GATHER);
        let progress = if is_motion_reduced(ui.ctx()) { 1.0 } else { gathered.min(1.0) as f32 };
        if progress < 1.0 {
            ui.ctx().request_repaint();
        }
        let painter = ui.painter().with_clip_rect(camera.area.intersect(ui.clip_rect()));
        let dots = Kept { version: self.dots, all: Arc::clone(&graph.dots) };
        draw::paint(&painter, draw::Frame { camera, progress, dots, looks: self.looks.clone() });
        self.draw_way(&painter, &camera, graph);
        if progress >= 0.7 {
            self.names = self.show_names(ui, &camera, graph, snapshot, (progress - 0.7) / 0.3);
        }
    }

    /// The steps between two things without a line in the graph: from a record to one that it links to.
    fn draw_way(&self, painter: &Painter, camera: &Camera, graph: &Graph) {
        const DOTS: usize = 48;
        let (Some(answer), Some((.., steps))) = (&self.answer, &self.lit_for) else { return };
        for step in answer.steps.iter().take(*steps) {
            let from = step.from.and_then(|from| answer.steps.get(from)?.node);
            let Some((from, to)) = from.zip(step.node) else { continue };
            if from == to || graph.around(to).any(|(_, other)| other == from) {
                continue;
            }
            let curve = Curve::between(&graph.nodes[from], &graph.nodes[to]);
            for k in 0..DOTS {
                let (at, depth) = camera.project(curve.at((k as f32 + 0.5) / DOTS as f32));
                if depth > 0.1 {
                    painter.circle_filled(at, 1.1, HOT);
                }
            }
        }
    }

    /// Says what the things and the places mean.
    pub(super) fn show_key(&mut self, ui: &mut Ui, area: Rect, graph: &Graph) {
        // The dots get dark behind the text.
        let mut shade = eframe::egui::Mesh::default();
        for (x, y, strength) in
            [(0, 0, 0.0), (1, 0, 0.0), (0, 1, 0.92), (1, 1, 0.92), (0, 2, 0.97), (1, 2, 0.97)]
        {
            let x = if x == 0 { area.left() } else { area.right() };
            let y = area.bottom() - [96.0, 52.0, 6.0][y];
            shade.colored_vertex(pos2(x, y), BLACK.gamma_multiply(strength));
        }
        for i in [0, 2] {
            shade.add_triangle(i, i + 1, i + 2);
            shade.add_triangle(i + 1, i + 2, i + 3);
        }
        ui.painter().add(Shape::mesh(shade));
        let place = Rect::from_min_max(
            pos2(area.left() + 18.0, area.bottom() - 54.0),
            area.max - vec2(18.0, 12.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            let p = palette(ui);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                for (radius, color, name) in [
                    (5.0, p.ink, "note"),
                    (3.2, Color32::from_rgb(158, 184, 224), "record that a note is about, or cites"),
                    (5.0, HOT, "selected, or in the answer"),
                ] {
                    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), radius, color);
                    ui.label(note(name, p));
                    ui.add_space(8.0);
                }
            });
            let step = graph.line_step();
            let text = if step > 1 {
                let count = with_separators(&graph.links.len().to_string());
                format!(
                    "There are {count} links. The picture has a line for 1 of {step}. Select a note to see its links in the panel."
                )
            } else {
                "A note stands halfway between its own place in the collection and the middle of the notes and \
                 records linked to it."
                    .into()
            };
            ui.label(note(text, p));
        });
        let corner =
            Rect::from_min_size(pos2(area.right() - 48.0, area.bottom() - 46.0), Vec2::splat(34.0));
        ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
            if icon_button(ui, icon::ARROWS_IN, "Back to the first view").clicked() {
                self.selected = None;
                self.goal = Self::default().goal;
            }
        });
    }
}
