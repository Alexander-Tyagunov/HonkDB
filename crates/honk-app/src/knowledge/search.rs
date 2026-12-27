//! The search, and the notes that an agent gets for a question.

use honk_core::{By as How, Found, Step};

use super::*;
use crate::notes::vector_of;

/// The time that a question can take.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The steps of a recall, the ids of the notes in their order, and the number of others that fit.
pub(super) type Got = (Vec<Step>, Vec<u64>, usize);

/// A step of a recall on the page.
pub(super) struct Way {
    /// Its sphere. A record without a note has none.
    pub node: Option<usize>,
    /// Its number in the answer. A step can be only on the way to a note.
    pub place: Option<usize>,
    /// The position of the step that it came from.
    pub from: Option<usize>,
    found: Found,
    by: How,
}

/// What a recall gave for a question.
pub(super) struct Answer {
    pub steps: Vec<Way>,
    /// The number of other notes that fit.
    more: usize,
    pub started: f64,
}

impl Answer {
    fn new(graph: &Graph, (steps, ids, more): Got, started: f64) -> Self {
        let way = |step: Step| {
            let (node, place) = match &step.found {
                Found::Note(id) => {
                    (graph.node_of_note(*id), ids.iter().position(|other| other == id))
                }
                Found::Record(record) => {
                    (graph.node_of_record(&record.collection, record.id), None)
                }
            };
            Way { node, place, from: step.from, found: step.found, by: step.by }
        };
        Self { steps: steps.into_iter().map(way).collect(), more, started }
    }

    /// The spheres of the notes in the answer, in their order.
    pub(super) fn found(&self) -> Vec<usize> {
        let mut found: Vec<_> = self.steps.iter().filter_map(|it| it.place.zip(it.node)).collect();
        found.sort_unstable();
        found.into_iter().map(|(_, node)| node).collect()
    }

    /// The number of a sphere in the answer.
    pub(super) fn place_of(&self, node: usize) -> Option<usize> {
        self.steps.iter().find(|step| step.node == Some(node))?.place
    }

    /// Takes the spheres of a new graph.
    pub(super) fn follow(&mut self, graph: &Graph) {
        for step in &mut self.steps {
            step.node = match &step.found {
                Found::Note(id) => graph.node_of_note(*id),
                Found::Record(record) => graph.node_of_record(&record.collection, record.id),
            };
        }
    }

    pub(super) fn explain(&self, ui: &mut Ui) {
        ui.add_space(4.0);
        if self.steps.iter().all(|step| step.place.is_none()) {
            ui.label("No note fits. The agent gets nothing.");
        } else {
            caption(ui, "An agent gets these notes, in this order");
        }
        if self.more > 0 {
            let text = format!("{} more fit, but have no place in the answer", self.more);
            ui.label(note(text, palette(ui)));
        }
    }

    /// Why the recall took this step, in a few words.
    pub(super) fn reason(&self, step: &Way, graph: &Graph) -> String {
        let note = step.node.and_then(|node| graph.note(node));
        let from = step.from.and_then(|from| self.steps.get(from));
        let reason = match (step.by, from.map(|from| from.place)) {
            (How::Start, _) => "start".into(),
            (How::Data, _) => "linked record".into(),
            (How::Words, _) => "has the words".into(),
            (How::Meaning, _) => "near in meaning".into(),
            (How::Link, Some(Some(place))) => format!("linked to {}", place + 1),
            (How::Link, _) => "linked".into(),
            (How::About, Some(_)) => "about this record".into(),
            (How::About, None) if note.is_some_and(|note| note.about.is_some()) => {
                "about the collection".into()
            }
            (How::About, None) => "about the database".into(),
        };
        match (step.place, &step.found) {
            (None, Found::Note(_)) => format!("{reason}, only on the way"),
            _ => reason,
        }
    }
}

impl Knowledge {
    pub(super) fn show_search(&mut self, ui: &mut Ui, graph: &Graph) {
        const HINT: &str = "Find a note, or ask a question";
        let input = TextEdit::singleline(&mut self.text)
            .hint_text(HINT)
            .char_limit(LONGEST)
            .margin(Margin::symmetric(10, 8))
            .desired_width(f32::INFINITY);
        let input = ui.add(input);
        input.widget_info(|| {
            let mut info = WidgetInfo::text_edit(true, "", &self.text, "");
            info.label = Some(HINT.into());
            info
        });
        if input.changed() {
            self.answer = None;
            self.asking = None;
            self.problem = None;
        }
        self.take_answer(ui, graph);
        if let Some(error) = &self.problem {
            problem(ui, error);
        }
        if self.answer.is_some() {
            if button(ui, icon::X, "Show all notes again", Button::Ghost).clicked() {
                self.answer = None;
                self.text.clear();
            }
            return;
        }
        if self.text.trim().is_empty() && self.asking.is_none() {
            return;
        }
        let is_enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if self.asking.is_some() {
                ui.spinner();
                return;
            }
            let ask = button(ui, icon::PATH, "Show what an agent gets", Button::Main);
            if ask.clicked() || is_enter {
                self.is_asked = true;
            }
            let count = self.hits.iter().flatten().filter(|is_hit| **is_hit).count();
            ui.label(note(format!("{count} with these words"), palette(ui)));
        });
    }

    /// Runs the recall that an agent runs for this question.
    pub(super) fn ask(&mut self, ui: &Ui, db: &Database) {
        if !std::mem::take(&mut self.is_asked) {
            return;
        }
        self.problem = None;
        let (db, text, start) = (db.clone(), self.text.clone(), self.start.take());
        self.asking = Some(Task::start(ui.ctx(), move || {
            let snapshot = db.read().map_err(|error| error.to_string())?;
            let file = snapshot.file().ok_or("A question needs a database file.")?;
            let (about, record) = start.unzip();
            let text = Some(text).filter(|text| !text.trim().is_empty());
            let wanted = Recall {
                vector: text.as_deref().and_then(vector_of),
                text,
                about,
                record,
                steps: true,
                timeout: Some(TIMEOUT),
                ..Recall::default()
            };
            let recalled = file.recall(&wanted).map_err(|error| error.to_string())?;
            let ids = recalled.notes.iter().map(|note| note.id).collect();
            Ok((recalled.steps, ids, recalled.more))
        }));
    }

    fn take_answer(&mut self, ui: &Ui, graph: &Graph) {
        match finished(&mut self.asking) {
            Some(Ok(got)) => {
                let answer = Answer::new(graph, got, ui.input(|i| i.time) + 0.25);
                let nodes: Vec<usize> = answer.steps.iter().filter_map(|step| step.node).collect();
                self.selected = None;
                self.look_at(graph, &nodes);
                self.answer = Some(answer);
            }
            Some(Err(error)) => self.problem = Some(error),
            None => {}
        }
    }

    /// Goes to a place from where all these things are in the picture.
    fn look_at(&mut self, graph: &Graph, nodes: &[usize]) {
        if nodes.is_empty() {
            return;
        }
        let count = nodes.len() as f32;
        let middle: Vec3 =
            [0, 1, 2].map(|k| nodes.iter().map(|n| graph.nodes[*n].at[k]).sum::<f32>() / count);
        let far = |n: &usize| {
            let at = graph.nodes[*n].at;
            (0..3).map(|k| (at[k] - middle[k]).powi(2)).sum::<f32>().sqrt()
        };
        let far = nodes.iter().map(far).fold(0.0, f32::max);
        self.goal[3..].copy_from_slice(&middle);
        self.goal[2] = (far / Camera::LENS * 1.7).clamp(0.9, START[2]);
    }

    pub(super) fn show_answer(&mut self, ui: &mut Ui, graph: &Graph, snapshot: &Snapshot) {
        let Some(answer) = &self.answer else { return };
        answer.explain(ui);
        let mut chosen = None;
        ui.spacing_mut().item_spacing.y = 1.0;
        for step in &answer.steps {
            let (sign, name) = match &step.found {
                Found::Note(id) => {
                    let note = graph.node_of_note(*id).and_then(|node| graph.note(node));
                    let topic = note.map(|note| plain_line(&note.topic)).unwrap_or_default();
                    let number = step.place.map_or(String::new(), |place| (place + 1).to_string());
                    ("", format!("{number}   {topic}"))
                }
                Found::Record(record) => {
                    let name = record_name(snapshot, &record.collection, record.id as i64);
                    (icon::TABLE, plain_line(&name))
                }
            };
            let is_selected = step.node.is_some() && self.selected == step.node;
            if nav(ui, sign, &name, &answer.reason(step, graph), is_selected) {
                chosen = step.node;
            }
        }
        if chosen.is_some() {
            self.select(graph, chosen);
        }
    }
}
