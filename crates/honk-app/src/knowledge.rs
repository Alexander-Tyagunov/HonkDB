//! What agents know: the notes of the database, their links and their records, as a graph of dots.
//!
//! The graph shows what the database really has: which note names which, and which notes a recall gives
//! for a question, in their order. It does not show the thoughts of a model.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    Align, Color32, CursorIcon, FontId, Frame, Key, Label, Layout, Margin, Rect, Response,
    RichText, ScrollArea, Sense, Shape, TextEdit, Ui, UiBuilder, Vec2, Visuals, WidgetInfo, pos2,
    vec2,
};
use egui_phosphor::regular as icon;
use honk_core::{Note, NoteRight, Recall};

use crate::app::Action;
use crate::cited::plain_line;
use crate::data::{Database, Snapshot};
use crate::grid::{self, name_in, record_name, start_of, with_separators};
use crate::notes::{About, NoteForm, Spot, readers};
use crate::scene::{Camera, Vec3};
use crate::task::{Task, finished};
use crate::theme::{glide, is_motion_reduced, medium, note, palette, strong, title};
use crate::ui::{
    Look as Button, button, caption, floating, heading, icon_button, nav, problem, tabs,
};

mod draw;
mod graph;
mod light;
mod list;
mod names;
mod panel;
mod place;
mod search;
mod stage;

use draw::{Kept, Look};
#[cfg(test)]
pub use graph::read_all;
use graph::{By, Graph, Kind};
use list::{Order, Rows};
use search::Answer;

const BLACK: Color32 = Color32::from_rgb(6, 7, 10);
const HOT: Color32 = Color32::from_rgb(241, 106, 81);
/// The first turn, tilt and distance.
const START: [f32; 3] = [0.55, 0.28, 4.7];
/// How long the dots need to come together.
const GATHER: f64 = 1.6;
/// The time of a change of the light.
const CHANGE: f64 = 0.22;
/// The time between two steps of an answer.
const STEP: f64 = 0.55;
/// The most names of notes in the picture.
const NAMES: usize = 26;
/// The most characters of a name in the picture.
const NAME: usize = 34;
const LONGEST: usize = 1_000;
/// The width of a panel on the picture.
const WIDTH: f32 = 330.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Graph,
    List,
}

pub struct Knowledge {
    graph: Option<Arc<Graph>>,
    is_stale: bool,
    loading: Option<Task<Result<Graph, String>>>,
    error: Option<String>,
    form: Form,
    text: String,
    /// The notes with the words of `text`, or `None` for all of them.
    hits: Option<Vec<bool>>,
    /// The text and the graph that `hits` are for.
    hits_for: (String, u64),
    order: Order,
    rows: Rows,
    /// The record where the next recall starts.
    start: Option<(String, u64)>,
    /// The button for an answer was pressed in this frame.
    is_asked: bool,
    /// The ids of the notes, and the number of others.
    asking: Option<Task<Result<search::Got, String>>>,
    /// The place where the graph goes next.
    spot: Option<Spot>,
    /// Why a question has no answer.
    problem: Option<String>,
    answer: Option<Answer>,
    selected: Option<usize>,
    pointed: Option<usize>,
    /// The names in the last picture, and their nodes.
    names: Vec<(Rect, usize)>,
    /// The panels over the last picture. No name goes under them.
    panels: Vec<Rect>,
    /// Turn, tilt, distance, and the point in the middle: now, and where the camera goes.
    now: [f32; 6],
    goal: [f32; 6],
    gathered: Option<f64>,
    dots: u64,
    looks: Kept<Look>,
    before: Arc<Vec<Look>>,
    wanted: Arc<Vec<Look>>,
    /// The state that `wanted` is for.
    lit_for: Option<(Option<usize>, String, usize)>,
    changed: f64,
}

impl Default for Knowledge {
    fn default() -> Self {
        let goal = [START[0], START[1], START[2], 0.0, 0.0, 0.0];
        Self {
            graph: None,
            is_stale: true,
            loading: None,
            error: None,
            form: Form::Graph,
            text: String::new(),
            hits: None,
            hits_for: (String::new(), 0),
            order: Order::default(),
            rows: Rows::default(),
            start: None,
            is_asked: false,
            asking: None,
            spot: None,
            problem: None,
            answer: None,
            selected: None,
            pointed: None,
            names: Vec::new(),
            panels: Vec::new(),
            now: [goal[0] - 0.9, goal[1] + 0.2, goal[2] * 1.25, 0.0, 0.0, 0.0],
            goal,
            gathered: None,
            dots: 0,
            looks: Kept { version: 0, all: Arc::default() },
            before: Arc::default(),
            wanted: Arc::default(),
            lit_for: None,
            changed: f64::MIN,
        }
    }
}

/// A number that is new for all views, because they share one place on the chip.
fn version(ui: &Ui) -> u64 {
    let id = eframe::egui::Id::unique("knowledge version");
    ui.ctx().data_mut(|d| {
        let version: &mut u64 = d.get_temp_mut_or_default(id);
        *version += 1;
        *version
    })
}

impl Knowledge {
    /// Goes to this place as soon as the notes are here.
    pub fn go(&mut self, spot: Spot) {
        self.form = Form::Graph;
        self.answer = None;
        self.text.clear();
        self.spot = Some(spot);
    }

    /// Reads the notes again after a change. The old ones stay until the new ones are here.
    pub fn reload(&mut self) {
        self.is_stale = true;
    }

    /// Shows `count` copies of the notes of a database, to measure a graph of this size.
    #[cfg(test)]
    pub fn fill(&mut self, ui: &eframe::egui::Context, snapshot: &Snapshot, count: usize) {
        let graph = Graph::with_copies(snapshot, count);
        self.graph = Some(Arc::new(graph));
        self.dots += 1_000_000;
        self.lit_for = None;
        self.selected = None;
        self.answer = None;
        self.text.clear();
        ui.request_repaint();
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.is_stale && self.loading.is_none() && self.asking.is_none() && !self.is_asked
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        if snapshot.note_right() == NoteRight::None {
            *self = Self::default();
            ui.label("You do not have the right to read the notes of agents here.");
            return None;
        }
        self.load(ui, db);
        let mut action = None;
        ui.horizontal(|ui| {
            heading(ui, "Knowledge");
            if let Some(graph) = &self.graph {
                let count = with_separators(&graph.notes.len().to_string());
                ui.label(note(count, palette(ui)).size(14.0));
            }
            ui.add_space(12.0);
            let forms = [(Form::Graph, "", "Graph"), (Form::List, "", "List")];
            tabs(ui, "knowledge", &forms, &mut self.form);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_write = snapshot.note_right() == NoteRight::Write;
                if can_write && button(ui, icon::PLUS, "Add a note", Button::Quiet).clicked() {
                    let node = self.selected.zip(self.graph.as_ref());
                    let about = node.and_then(|(node, graph)| about_of(graph, node, snapshot));
                    let form = NoteForm::new(about.unwrap_or_default());
                    action = Some(Action::WriteNote(Box::new(form)));
                }
            });
        });
        ui.add_space(8.0);
        if let Some(error) = &self.error {
            problem(ui, error);
            return None;
        }
        let Some(graph) = self.graph.clone() else {
            ui.spinner();
            return None;
        };
        if graph.notes.is_empty() {
            ui.label("There are no notes yet.");
            ui.add_space(4.0);
            ui.label(note(
                "An agent writes a note when it learns something about your data, for example a rule or the \
                 habit of a customer. You can write notes too, and an agent reads them before it answers.",
                palette(ui),
            ));
            return action;
        }
        if let Some(spot) = self.spot.take_if(|_| self.loading.is_none()) {
            self.select(&graph, graph.at_spot(&spot));
        }
        let shown = match self.form {
            Form::Graph => self.show_stage(ui, &graph, snapshot),
            Form::List => self.show_list(ui, &graph, snapshot),
        };
        self.ask(ui, db);
        action.or(shown)
    }

    fn load(&mut self, ui: &Ui, db: &Database) {
        if self.is_stale && self.loading.is_none() {
            self.is_stale = false;
            let db = db.clone();
            self.loading = Some(Task::start(ui.ctx(), move || {
                Graph::load(&db.read().map_err(|error| error.to_string())?)
            }));
        }
        match finished(&mut self.loading) {
            Some(Ok(graph)) => self.replace(ui, graph),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if self.hits_for.1 != self.dots || self.hits_for.0 != self.text {
            self.hits_for = (self.text.clone(), self.dots);
            self.hits = self.graph.as_ref().and_then(|graph| graph.with_words(&self.text));
        }
    }

    /// Takes a new graph. What the person looks at stays, when it is still there.
    fn replace(&mut self, ui: &Ui, graph: Graph) {
        if let Some(old) = &self.graph {
            let now = |node: usize| graph.find(old.nodes.get(node)?);
            self.selected = self.selected.and_then(now);
            if let Some(answer) = &mut self.answer {
                answer.follow(&graph);
            }
        }
        self.pointed = None;
        self.names.clear();
        self.error = None;
        self.graph = Some(Arc::new(graph));
        self.dots = version(ui);
        self.lit_for = None;
        self.gathered.get_or_insert(ui.input(|i| i.time));
    }

    /// Returns `true` for a note with all words of the search. `at` is its position in the notes.
    fn is_hit(&self, at: usize) -> bool {
        self.hits.as_ref().is_none_or(|hits| hits.get(at) == Some(&true))
    }

    /// Selects a thing and goes to it.
    fn select(&mut self, graph: &Graph, node: Option<usize>) {
        self.selected = node;
        let Some(node) = node.and_then(|n| graph.nodes.get(n)) else { return };
        self.goal[3..].copy_from_slice(&node.at);
        let near = match node.kind {
            Kind::Cloud => node.radius / Camera::LENS * 1.35,
            _ => (node.radius * 34.0).clamp(0.35, 2.4),
        };
        self.goal[2] = near.clamp(0.3, START[2]);
    }
}

/// What a new note is about when this thing is selected.
fn about_of(graph: &Graph, node: usize, snapshot: &Snapshot) -> Option<About> {
    let it = graph.nodes.get(node)?;
    let of = |collection: &Option<String>| About { collection: collection.clone(), record: None };
    match (it.kind, graph.note(node)) {
        (Kind::Record, _) => {
            let name = record_name(snapshot, it.collection.as_deref()?, it.id as i64);
            Some(About { record: Some((it.id, name)), ..of(&it.collection) })
        }
        (_, Some(note)) => Some(of(&note.about)),
        _ => Some(of(&it.collection)),
    }
}
