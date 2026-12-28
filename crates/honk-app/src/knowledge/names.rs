//! The names in the picture.

use super::*;

impl Knowledge {
    pub(super) fn show_names(
        &self,
        ui: &Ui,
        camera: &Camera,
        graph: &Graph,
        snapshot: &Snapshot,
        light: f32,
    ) -> Vec<(Rect, usize)> {
        let painter = ui.painter().with_clip_rect(camera.area.intersect(ui.clip_rect()));
        let ink = palette(ui).ink;
        // The most important ones first, because a later name does not cover an earlier one.
        let mut wanted: Vec<(usize, bool)> = Vec::new();
        wanted.extend(self.selected.map(|n| (n, true)));
        wanted.extend(self.pointed.map(|n| (n, true)));
        if let Some(answer) = &self.answer {
            wanted.extend(answer.found().into_iter().map(|n| (n, true)));
            let on_the_way = answer.steps.iter().filter(|step| step.place.is_none());
            wanted.extend(on_the_way.filter_map(|step| Some((step.node?, false))));
        }
        if let Some(selected) = self.selected {
            wanted.extend(graph.around(selected).map(|(_, other)| (other, false)));
        }
        let mut seen = HashSet::new();
        wanted.retain(|(n, _)| seen.insert(*n));
        // The things that the person looks at. A name goes across one of them only when it has no other place.
        let seen_at = |n: &usize| {
            let node = graph.nodes.get(*n).filter(|node| node.kind != Kind::Cloud)?;
            let (at, depth) = camera.project(node.at);
            let size = Vec2::splat(2.0 * camera.size_at(node.radius, depth));
            (depth > 0.1).then(|| Rect::from_center_size(at, size))
        };
        let dots: Vec<Rect> = wanted.iter().take(NAMES).filter_map(|(n, _)| seen_at(n)).collect();
        let inside = camera.area.shrink(6.0);
        let mut taken: Vec<(Rect, usize)> = Vec::new();
        let mut show = |n: usize, text: String, font: FontId, ink: Color32| {
            let node = &graph.nodes[n];
            let (at, depth) = camera.project(node.at);
            if depth < 0.1 || !camera.area.contains(at) {
                return;
            }
            let ink = ink.gamma_multiply(light);
            let text = painter.layout_no_wrap(text, font, ink);
            let (size, away) = (text.size(), camera.size_at(node.radius, depth) + 5.0);
            // Over the thing, or below it, or beside it. The first two move away from the edge.
            let (least, most) = (inside.left(), (inside.right() - size.x).max(inside.left()));
            let middle = (at.x - size.x / 2.0).clamp(least, most);
            let places = [
                pos2(middle, at.y - away - size.y),
                pos2(middle, at.y + away),
                pos2(at.x + away, at.y - size.y / 2.0),
                pos2(at.x - away - size.x, at.y - size.y / 2.0),
            ];
            let is_free = |place: &Rect| {
                inside.contains_rect(*place)
                    && !self.panels.iter().any(|it| it.expand(6.0).intersects(*place))
                    && !taken.iter().any(|(it, _)| it.expand(3.0).intersects(*place))
            };
            let free = places.map(|at| Rect::from_min_size(at, size)).into_iter().filter(is_free);
            let covered = |place: &Rect| dots.iter().filter(|dot| dot.intersects(*place)).count();
            // Of the places that are as good, this takes the first one.
            let Some(place) = free.min_by_key(covered) else { return };
            taken.push((place, n));
            let plate = place.expand2(vec2(5.0, 1.0));
            painter.add(Shape::rect_filled(plate, 5.0, BLACK.gamma_multiply(0.6 * light)));
            painter.galley(place.min, text, ink);
        };
        let name = |n: usize| {
            let node = &graph.nodes[n];
            match (node.kind, &node.collection) {
                (Kind::Record, Some(name)) => {
                    name_in(&record_name(snapshot, name, node.id as i64), name, node.id)
                }
                _ => graph.note(n).map(|note| note.topic.clone()).unwrap_or_default(),
            }
        };
        for (n, is_strong) in wanted.into_iter().take(NAMES) {
            if graph.nodes.get(n).is_none_or(|node| node.kind == Kind::Cloud) {
                continue;
            }
            let place = self.answer.as_ref().and_then(|answer| answer.place_of(n));
            let mut text = start_of(&plain_line(&name(n)), NAME).into_owned();
            if let Some(place) = place {
                text = format!("{}  {text}", place + 1);
            }
            let font = FontId::new(12.5, if is_strong { strong() } else { medium() });
            show(n, text, font, ink);
        }
        for (n, node) in graph.nodes[..graph.first_note].iter().enumerate() {
            if node.radius <= 0.0 {
                continue;
            }
            let text = node.collection.clone().unwrap_or_else(|| "Whole database".into());
            let ink = ink.gamma_multiply(0.85);
            show(n, text, FontId::new(14.0, strong()), ink);
        }
        // Then the notes that are near.
        if self.answer.is_none() && self.selected.is_none() {
            let mut near: Vec<(f32, usize)> = Vec::new();
            for (n, node) in graph.nodes.iter().enumerate().skip(graph.first_note) {
                if node.kind != Kind::Note {
                    break;
                }
                if !self.is_hit(n - graph.first_note) {
                    continue;
                }
                let (at, depth) = camera.project(node.at);
                if depth > 0.1 && camera.area.contains(at) {
                    let size = camera.size_at(node.radius, depth);
                    if size > 9.0 || self.hits.is_some() {
                        near.push((-size, n));
                    }
                }
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, n) in near.into_iter().take(NAMES) {
                let text = start_of(&plain_line(&name(n)), NAME).into_owned();
                show(n, text, FontId::proportional(11.5), ink.gamma_multiply(0.8));
            }
        }
        taken
    }
}
