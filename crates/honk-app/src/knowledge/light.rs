//! The light of each part, for the selection, the search and the answer.

use super::*;

impl Knowledge {
    /// Gives each part its light for the selection, the search or the answer.
    pub(super) fn light(&mut self, ui: &Ui, graph: &Graph) {
        let now = ui.input(|i| i.time);
        let is_quick = is_motion_reduced(ui.ctx());
        let steps = self.answer.as_ref().map_or(0, |answer| {
            let gone = if is_quick { f64::MAX } else { (now - answer.started) / STEP };
            (gone.max(0.0) as usize).min(answer.steps.len())
        });
        if self.answer.as_ref().is_some_and(|answer| steps < answer.steps.len()) {
            ui.ctx().request_repaint();
        }
        let state = (self.selected, self.text.clone(), steps);
        if self.lit_for.as_ref() != Some(&state) {
            self.before = if self.looks.all.len() == graph.parts() + 1 {
                Arc::clone(&self.looks.all)
            } else {
                Arc::default()
            };
            self.wanted = Arc::new(self.looks_for(graph, steps));
            self.lit_for = Some(state);
            self.changed = now;
            self.looks.version = 0;
        }
        let part = if is_quick || self.before.is_empty() {
            1.0
        } else {
            ((now - self.changed) / CHANGE).clamp(0.0, 1.0) as f32
        };
        if part >= 1.0 {
            if !Arc::ptr_eq(&self.looks.all, &self.wanted) {
                self.looks = Kept { version: version(ui), all: Arc::clone(&self.wanted) };
            }
            return;
        }
        let mix = |(a, b): (&Look, &Look)| std::array::from_fn(|k| a[k] + (b[k] - a[k]) * part);
        let all = self.before.iter().zip(self.wanted.iter()).map(mix).collect();
        self.looks = Kept { version: version(ui), all: Arc::new(all) };
        ui.ctx().request_repaint();
    }

    pub(super) fn looks_for(&self, graph: &Graph, steps: usize) -> Vec<Look> {
        const WHITE: [f32; 3] = [0.93, 0.93, 0.95];
        const COOL: [f32; 3] = [0.62, 0.72, 0.88];
        let look = |color: [f32; 3], light: f32| {
            [color[0], color[1], color[2], light, -1.0, 1.0, 1.0, 0.0]
        };
        let is_search = self.hits.is_some() && self.answer.is_none();
        let is_quiet = is_search || self.answer.is_some() || self.selected.is_some();
        let mut looks: Vec<Look> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(n, node)| match node.kind {
                Kind::Cloud => look(WHITE, if is_quiet { 0.24 } else { 0.55 }),
                Kind::Record => look(COOL, if is_quiet { 0.30 } else { 0.95 }),
                Kind::Note if is_search => {
                    let fits = self.is_hit(n - graph.first_note);
                    look(WHITE, if fits { 1.0 } else { 0.08 })
                }
                Kind::Note => look(WHITE, if is_quiet { 0.22 } else { 1.0 }),
            })
            .collect();
        let link = if is_quiet { 0.07 } else { 0.36 };
        looks.extend(graph.links.iter().map(|_| look(WHITE, link)));
        looks.push(look(WHITE, 0.6));
        let first_link = graph.nodes.len();
        if let Some(answer) = &self.answer {
            for step in &answer.steps[..steps] {
                let Some(node) = step.node else { continue };
                // A step on the way to a note is a little darker than a note of the answer.
                let light = if step.place.is_some() { 1.0 } else { 0.7 };
                looks[node][4..7].copy_from_slice(&[light, 1.25, 1.0]);
                let from = step.from.and_then(|from| answer.steps[from].node);
                for (l, other) in graph.around(node) {
                    if Some(other) == from {
                        looks[first_link + l][4..7].copy_from_slice(&[1.0, 1.5, 0.95]);
                    } else if graph.nodes[other].kind == Kind::Record {
                        looks[first_link + l][3] = 0.4;
                        looks[other][3] = 1.0;
                    }
                }
            }
        }
        if let Some(node) = self.selected.filter(|n| *n < graph.nodes.len()) {
            if graph.nodes[node].kind == Kind::Cloud {
                for note in graph.notes_of(node) {
                    looks[note][3] = 1.0;
                }
            }
            looks[node][4..7].copy_from_slice(&[1.0, 1.2, 1.0]);
            for (l, other) in graph.around(node) {
                looks[first_link + l][4..7].copy_from_slice(&[1.0, 1.3, 0.85]);
                looks[other][3] = 1.0;
            }
        }
        looks
    }
}
