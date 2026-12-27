//! The query editor: suggestions, errors with a correction, and the rows after each stage.

use std::ops::Range;

use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{
    Context, EventFilter, FocusDirection, FontId, Frame, Key, Modifiers, RichText, Stroke,
    TextBuffer, TextEdit, Ui, accesskit::Live,
};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, Error, Field, InputError, QueryResult, Type, stages};

use crate::app::Action;
use crate::cited::{CitedQuery, with_codes};
use crate::data::{Database, Snapshot};
use crate::grid::{self, with_separators};
use crate::plates::{self, Plate};
use crate::plot::PlotView;
use crate::suggest::{suggest, word_start};
use crate::task::{Task, finished};
use crate::theme::{Palette, note, palette};
use crate::ui::{Look, button, card, heading};
use crate::values::{Values, ValuesInput};

/// More rows than this do not help a person, and they use much memory.
const MAX_ROWS: usize = 100_000;

type Answer = Result<QueryResult, Problem>;

#[derive(Default)]
pub struct QueryView {
    text: String,
    /// The query that ran last. The user can edit `text` after it.
    ran: String,
    /// The byte range of each stage in `ran`.
    stages: Vec<Range<usize>>,
    /// The stage whose rows are in the table.
    shown: usize,
    answer: Option<Answer>,
    running: Option<Task<Answer>>,
    /// The number of rows after each stage.
    counts: Vec<Option<u64>>,
    counting: Option<Task<Vec<Option<u64>>>>,
    /// The plot of the rows, when it is in the place of the table.
    pub plot: Option<PlotView>,
    /// The suggestions take these keys. The last frame showed them, so a key does what the user saw.
    keys: SuggestionKeys,
    /// The last frame had the focus in the editor, so a pasted text goes there.
    has_focus: bool,
    values: ValuesInput,
    /// The values of the query that ran last.
    ran_with: Values,
    /// The text for which the user closed the suggestions.
    closed: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct SuggestionKeys {
    /// Tab fills in the first suggestion. Without a hint, Tab moves the focus.
    tab: bool,
    /// Escape closes the suggestions.
    escape: bool,
}

/// Why a query failed. An input error has a position in the text.
struct Problem {
    message: String,
    input: Option<Box<InputError>>,
}

impl From<&'static str> for Problem {
    fn from(message: &'static str) -> Self {
        Self { message: message.to_owned(), input: None }
    }
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        match error {
            Error::Input(input) => Self { message: input.to_string(), input: Some(input.into()) },
            other => Self { message: other.to_string(), input: None },
        }
    }
}

impl QueryView {
    /// Puts the query of a citation in the editor, and does not run it.
    pub fn cited(CitedQuery { text, params }: CitedQuery) -> Self {
        Self { text, values: ValuesInput::cited(params), ..Self::default() }
    }

    /// As a person who writes the values and the zone too.
    #[cfg(test)]
    pub fn run_with(&mut self, ctx: &Context, db: &Database, text: &str, values: ValuesInput) {
        (self.text, self.values, self.plot) = (text.into(), values, None);
        self.start(ctx, db);
    }

    /// Puts `text` in the editor and runs it.
    pub fn run(&mut self, ctx: &Context, db: &Database, text: String) {
        self.text = text;
        self.values = ValuesInput::cited(None);
        self.plot = None;
        self.start(ctx, db);
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The answer as the JSON of the other programs.
    #[cfg(test)]
    pub fn json(&self) -> serde_json::Value {
        match self.answer.as_ref().unwrap() {
            Ok(result) => {
                let text = result.clone().into_exact_json_within(usize::MAX).unwrap();
                serde_json::from_str(&text).unwrap()
            }
            Err(problem) => {
                let input = problem.input.as_ref().unwrap();
                let place = input.span.clone().map(|span| (span.start, span.end)).unzip();
                serde_json::json!({
                    "error": { "code": input.code_name(), "start": place.0, "end": place.1 }
                })
            }
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        let is_plot_ready = self.plot.as_ref().is_none_or(PlotView::is_ready);
        self.running.is_none() && self.counting.is_none() && is_plot_ready
    }

    /// Reads the data of the plot again after a change.
    pub fn reload_plot(&mut self) {
        if let Some(plot) = &mut self.plot {
            plot.reload();
        }
    }

    /// Removes the rows, the plot and the numbers after a purge, because they can have values that must
    /// go away. A query that still runs loses its answer. The text stays.
    pub fn forget(&mut self) {
        *self = Self { text: std::mem::take(&mut self.text), ..Self::default() };
    }

    fn start(&mut self, ctx: &Context, db: &Database) {
        self.ran = self.text.clone();
        self.stages = stages(&self.ran).unwrap_or_default();
        self.shown = self.stages.len().saturating_sub(1);
        self.counts = Vec::new();
        match self.values.read() {
            Ok(values) => self.ran_with = values,
            Err(error) => {
                (self.running, self.counting) = (None, None);
                self.answer = Some(Err(error.into()));
                return;
            }
        }
        self.read_rows(ctx, db, self.ran.clone());
        let prefixes: Vec<String> =
            self.stages.iter().map(|stage| self.ran[..stage.end].to_owned()).collect();
        let (db, values) = (db.clone(), self.ran_with.clone());
        self.counting = Some(Task::start(ctx, move || {
            prefixes.iter().map(|query| count_rows(&db, query, &values)).collect()
        }));
    }

    fn read_rows(&mut self, ctx: &Context, db: &Database, query: String) {
        let db = db.clone();
        // In the whole query, a value without its name is a mistake of the person.
        let is_whole = query == self.ran;
        let values = if is_whole { self.ran_with.clone() } else { self.ran_with.only_for(&query) };
        self.running = Some(Task::start(ctx, move || {
            values.query(&db.read()?, &query, MAX_ROWS).map_err(Problem::from)
        }));
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        if let Some(answer) = finished(&mut self.running) {
            self.answer = Some(answer);
            if let Some(earlier) = self.plot.take() {
                self.plot = self.new_plot().map(|plot| plot.with_settings_of(&earlier));
            }
        }
        if let Some(counts) = finished(&mut self.counting) {
            self.counts = counts;
        }
        let p = palette(ui);
        heading(ui, "Ask a query");
        ui.add_space(4.0);
        // The editor must not get this key, because it would add a line.
        let run_key = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        if self.has_focus
            && let Some(query) = CitedQuery::pasted(ui.ctx())
        {
            *self = Self { has_focus: true, ..Self::cited(query) };
        }
        let earlier = self.text.clone();
        card(ui, |ui| self.show_editor(ui, snapshot));
        self.values.show(ui, &self.text, self.text != earlier, snapshot);
        self.show_hidden(ui);
        let mut action = None;
        ui.horizontal(|ui| {
            let shortcut = if cfg!(target_os = "macos") { "Cmd+Enter" } else { "Ctrl+Enter" };
            if button(ui, icon::PLAY, "Run query", Look::Main).on_hover_text(shortcut).clicked()
                || run_key
            {
                self.start(ui.ctx(), db);
            }
            if self.running.is_some() {
                ui.spinner();
            }
            self.show_status(ui, p);
            let is_done = matches!(self.answer, Some(Ok(_)));
            if is_done && button(ui, icon::EXPORT, "Export", Look::Ghost).clicked() {
                action = Some(Action::ExportWith(self.ran.clone(), self.ran_with.clone()));
            }
            let (sign, name) = if self.plot.is_some() {
                (icon::TABLE, "Rows")
            } else {
                (icon::CHART_PIE_SLICE, "Plot")
            };
            if is_done && !self.ran_with.is_empty() {
                ui.label(note("A plot uses no values and no other time zone.", p));
            } else if is_done && button(ui, sign, name, Look::Ghost).clicked() {
                self.plot = if self.plot.is_some() { None } else { self.new_plot() };
            }
        });
        if self.answer.is_none() && self.running.is_none() {
            return self.show_examples(ui, db, snapshot).or(action);
        }
        if self.show_problem(ui, &mut action) {
            self.start(ui.ctx(), db);
        }
        ui.add_space(6.0);
        if !matches!(self.answer, Some(Ok(_))) {
            return action;
        }
        self.show_plates(ui, db);
        if let Some(plot) = &mut self.plot {
            return action.or(plot.show(ui, db, snapshot));
        }
        let Some(Ok(result)) = &self.answer else { return None };
        action.or(grid::result(ui, snapshot, self.ran_with.zone_in(snapshot), result))
    }

    /// A plot of the rows on the screen: the query up to the selected stage.
    fn new_plot(&self) -> Option<PlotView> {
        let Some(Ok(result)) = &self.answer else { return None };
        if !self.ran_with.is_empty() {
            return None;
        }
        let end = self.stages.get(self.shown).map_or(self.ran.len(), |stage| stage.end);
        Some(PlotView::of_query(self.ran[..end].to_owned(), result.columns.clone()))
    }

    fn show_plates(&mut self, ui: &mut Ui, db: &Database) {
        if self.stages.len() < 2 {
            return;
        }
        let plate = |(i, stage): (usize, &Range<usize>)| Plate {
            text: self.ran[stage.clone()].to_owned(),
            rows: self.counts.get(i).copied().flatten(),
        };
        let row: Vec<Plate> = self.stages.iter().enumerate().map(plate).collect();
        if let Some(stage) = plates::show(ui, &row, Some(self.shown)) {
            self.shown = stage;
            let query = self.ran[..self.stages[stage].end].to_owned();
            self.read_rows(ui.ctx(), db, query);
        }
        ui.add_space(6.0);
    }

    /// The place of the error in the editor. It is right only while the text is the one that ran and its
    /// answer is there: the place of an earlier error can be behind the end of a new text. The server of a
    /// cloud database can send any numbers, also ones inside of a letter.
    fn mark(&self) -> Option<Range<usize>> {
        match &self.answer {
            Some(Err(problem)) if self.text == self.ran && self.running.is_none() => {
                let place = problem.input.as_ref()?.span.clone()?;
                self.text.get(place.clone()).map(|_| place)
            }
            _ => None,
        }
    }

    fn show_editor(&mut self, ui: &mut Ui, snapshot: &Snapshot) {
        let p = palette(ui);
        let mark = self.mark();
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
            let mut job = highlight(text.as_str(), mark.as_ref(), p);
            job.wrap.max_width = width;
            ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        // The editor must not get these keys, because it would add a tab.
        let (back, fill, close) = ui.input_mut(|i| {
            let SuggestionKeys { tab, escape } = self.keys;
            // Shift+Tab is first, because a search for Tab also finds it.
            let back = tab && i.consume_key(Modifiers::SHIFT, Key::Tab);
            let fill = tab && i.consume_key(Modifiers::NONE, Key::Tab);
            (back, fill, escape && i.consume_key(Modifiers::NONE, Key::Escape))
        });
        if back {
            ui.memory_mut(|m| m.move_focus(FocusDirection::Previous));
        }
        let output = TextEdit::multiline(&mut self.text)
            .id_salt("query")
            .hint_text("orders | where total > 100 | sort -total | take 10")
            .desired_width(f32::INFINITY)
            .desired_rows(2)
            .margin(2)
            .frame(Frame::NONE)
            .layouter(&mut layouter)
            .show(ui);
        let words = output.cursor_range.map(|cursor| {
            let chars = self.text.char_indices().map(|(at, _)| at);
            let at = chars.chain([self.text.len()]).nth(cursor.primary.index.into());
            let at = at.unwrap_or(self.text.len());
            (at, suggest(&self.text[..at], snapshot.catalog()))
        });
        let (at, mut words) = words.unwrap_or_default();
        if close {
            self.closed = Some(self.text.clone());
        } else if output.response.gained_focus() || self.closed.as_ref() != Some(&self.text) {
            self.closed = None;
        }
        if self.closed.is_some() {
            words.clear();
        }
        // Before the first letter each word is only a guess, and Tab must still leave the editor.
        // In the middle of a word, the rest of that word would stay.
        let rest = &self.text[at..];
        let is_at_end = word_start(rest) > 0 || rest.is_empty();
        let is_started = word_start(&self.text[..at]) < at && is_at_end;
        let has_focus = output.response.has_focus();
        self.has_focus = has_focus;
        self.keys = SuggestionKeys {
            tab: has_focus && is_started && !words.is_empty(),
            escape: has_focus && !words.is_empty(),
        };
        // Without this, egui moves the focus before the editor sees the key.
        ui.memory_mut(|m| {
            let SuggestionKeys { tab, escape } = self.keys;
            let arrows =
                EventFilter { horizontal_arrows: true, vertical_arrows: true, tab, escape };
            m.set_focus_lock_filter(output.response.id, arrows);
        });
        let mut chosen = words.first().filter(|_| fill && self.keys.tab).cloned();
        // The line keeps its height without words, so that the buttons below do not move.
        ui.horizontal(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            for (i, word) in words.into_iter().enumerate() {
                let is_clicked = ui.button(RichText::new(&word).monospace().size(12.5)).clicked();
                // The hint is next to the word that Tab fills in.
                if i == 0 && self.keys.tab {
                    let hint = ui.label(note("Press Tab to autofill", p));
                    ui.ctx().accesskit_node_builder(hint.id, |node| {
                        node.set_value(format!("Press Tab to autofill {word}"));
                        node.set_live(Live::Polite);
                    });
                }
                if is_clicked {
                    chosen = Some(word);
                }
            }
        });
        if let Some(word) = chosen {
            let start = word_start(&self.text[..at]);
            self.text.replace_range(start..at, &word);
            let end = self.text[..start + word.len()].chars().count();
            let mut state = output.state;
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(end))));
            state.store(ui.ctx(), output.response.id);
            output.response.request_focus();
        }
    }

    /// Shows the signs that nobody can see in the query and in its values.
    fn show_hidden(&self, ui: &mut Ui) {
        for text in [with_codes(&self.text), self.values.hidden()].into_iter().flatten() {
            let text =
                format!("This text has signs that nobody can see. With their codes, it is: {text}");
            crate::ui::problem(ui, &text);
        }
    }

    fn show_status(&self, ui: &mut Ui, p: &Palette) {
        let Some(Ok(result)) = &self.answer else { return };
        let stats = &result.stats;
        let rows = with_separators(&result.rows.len().to_string());
        let more = if stats.truncated { ", and more exist" } else { "" };
        let ms = stats.elapsed.as_secs_f64() * 1000.0;
        let scanned = with_separators(&stats.scanned.to_string());
        let plan = &stats.plan;
        let text = format!("{rows} rows{more} in {ms:.2} ms. Read {scanned} records: {plan}.");
        ui.label(note(text, p));
    }

    /// Shows an error. Returns `true` when the user accepts the correction.
    fn show_problem(&mut self, ui: &mut Ui, action: &mut Option<Action>) -> bool {
        let Some(Err(problem)) = &self.answer else { return false };
        let mut fix = None;
        ui.horizontal_wrapped(|ui| {
            crate::ui::problem(ui, &problem.message);
            if let Some(input) = &problem.input
                && let Some(place) = self.mark()
                && let Some(word) = correction(input)
                && button(ui, icon::CHECK, &format!("Use {word}"), Look::Quiet).clicked()
            {
                fix = Some((place, word.to_owned()));
            }
            if problem.input.is_some() && ui.link("Common mistakes").clicked() {
                *action = Some(Action::Help("query-mistakes"));
            }
        });
        let Some((place, word)) = fix else { return false };
        self.text.replace_range(place, &word);
        true
    }

    fn show_examples(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        ui.add_space(18.0);
        ui.label("A query in LobsterQuery starts with a collection. Each | sends the rows to the next stage. For example:");
        for collection in snapshot.catalog().collections.iter().take(4) {
            for query in examples(collection) {
                if ui.link(RichText::new(&query).monospace()).clicked() {
                    self.run(ui.ctx(), db, query);
                }
            }
        }
        ui.add_space(8.0);
        let mut action = None;
        ui.horizontal(|ui| {
            for (name, address) in [
                ("Learn LobsterQuery", "query-guide"),
                ("Common mistakes", "query-mistakes"),
                ("All functions", "query-reference#functions"),
            ] {
                if ui.link(name).clicked() {
                    action = Some(Action::Help(address));
                }
                ui.add_space(8.0);
            }
        });
        action
    }
}

/// The newest records, and a total for each month when there is a date.
fn examples(collection: &Collection) -> Vec<String> {
    let name = &collection.name;
    let mut queries = vec![format!("{name} | sort -id | take 20")];
    let is_date = |f: &&Field| matches!(f.ty, Type::Date | Type::Timestamp);
    if let Some(date) = collection.fields.iter().find(is_date) {
        let is_amount = |ty: &Type| matches!(ty, Type::Decimal | Type::Money(_) | Type::Float);
        let amount = collection.fields.iter().find(|f| is_amount(&f.ty));
        let total = amount.map_or("n = count()".into(), |f| format!("total = sum({})", f.name));
        queries.push(format!("{name} | group month = month({}) | agg {total}", date.name));
    } else if let Some(link) = collection.fields.iter().find(|f| matches!(f.ty, Type::Link(_))) {
        queries.push(format!("{name} | group {} | agg n = count() | sort -n | take 10", link.name));
    }
    queries
}

fn count_rows(db: &Database, query: &str, values: &Values) -> Option<u64> {
    let query = format!("{query} | agg n = count()");
    let result = values.only_for(&query).query(&db.read().ok()?, &query, 1).ok()?;
    match result.rows.first()?.first()? {
        lobster_core::Value::Int(count) => u64::try_from(*count).ok(),
        _ => None,
    }
}

/// The word in a hint such as `did you mean 'total'?`.
fn correction(error: &InputError) -> Option<&str> {
    error.hint.as_ref()?.strip_prefix("did you mean '")?.strip_suffix("'?")
}

/// Colors the name of each stage, and underlines the problem.
fn highlight(text: &str, mark: Option<&Range<usize>>, p: &Palette) -> LayoutJob {
    let mut names = Vec::new();
    for stage in stages(text).unwrap_or_default() {
        let part = &text[stage.clone()];
        let len = part.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(part.len());
        names.push(stage.start..stage.start + len);
        // `group` and `agg` are one stage with two names.
        if let Some(at) = part.find("| agg ") {
            names.push(stage.start + at + 2..stage.start + at + 5);
        }
    }
    let mut cuts: Vec<usize> = names.iter().chain(mark).flat_map(|r| [r.start, r.end]).collect();
    cuts.extend([0, text.len()]);
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let is_in = |range: &Range<usize>| range.start <= start && end <= range.end;
        let color = if names.iter().any(is_in) { p.live } else { p.ink };
        let mut format = TextFormat::simple(FontId::monospace(15.0), color);
        if mark.is_some_and(is_in) {
            format.color = p.cooked;
            format.underline = Stroke::new(2.0, p.cooked);
        }
        job.append(&text[start..end], 0.0, format);
    }
    job
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn an_earlier_error_marks_nothing_in_a_new_text() {
        let mut error = InputError::new("no such field");
        error.span = Some(8..14);
        let mut view = QueryView {
            text: "things | nothing".into(),
            ran: "things | nothing".into(),
            answer: Some(Err(Error::Input(error).into())),
            ..QueryView::default()
        };
        assert_eq!(view.mark(), Some(8..14));
        // The new query has no answer yet, and the old one is still on the screen.
        let (send, wait) = channel::<()>();
        (view.text, view.ran) = ("x".into(), "x".into());
        view.running = Some(Task::start(&Context::default(), move || {
            let _ = wait.recv();
            Err(Problem::from("never"))
        }));
        assert_eq!(view.mark(), None);
        drop(send);
    }

    #[test]
    #[expect(clippy::reversed_empty_ranges, reason = "a wrong server can send it")]
    fn a_wrong_place_of_an_error_marks_nothing() {
        for (place, is_good) in [
            (9..11, true),
            (10..11, false),
            (9..10, false),
            (9..90, false),
            (90..99, false),
            (5..2, false),
        ] {
            let mut error = InputError::new("no such field").hint("did you mean 'a'?");
            error.span = Some(place.clone());
            let view = QueryView {
                text: "things | \u{e4}".into(),
                ran: "things | \u{e4}".into(),
                answer: Some(Err(Error::Input(error).into())),
                ..QueryView::default()
            };
            assert_eq!(view.mark(), is_good.then_some(place));
        }
    }
}
