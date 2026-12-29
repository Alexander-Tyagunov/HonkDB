//! The command menu: all places and actions behind one key.

use eframe::egui::{
    Align2, Area, Color32, Context, FontId, Frame, Id, Key, Margin, Modifiers, Order, Role,
    ScrollArea, Sense, Stroke, TextEdit, ThemePreference, Ui, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use honk_core::Catalog;

use crate::cited::{Citation, CitedQuery, NO_RECORD};
use crate::theme::{appear, icons, is_motion_reduced, medium, palette, reduce_motion, shadow};
use crate::tree::Tree;
use crate::workspace::View;

/// What a person can select in the menu.
#[derive(Clone)]
pub enum Command {
    /// Shows a collection as a table, charts or a plot.
    Open(String, View),
    Go(View),
    Query(String),
    /// Opens the record that an agent cited.
    Cited(Citation),
    /// Puts the query that an agent cited in the editor.
    CitedQuery(CitedQuery),
    NewCollection,
    /// The dialogs of the open collection.
    Rules,
    Rename,
    NewField,
    Indexes,
    Zone,
    /// Opens the web app for this database.
    WebView,
    Close,
    /// Shows another database of the app, and opens it when it is closed.
    Database(u64),
    /// Shows the page that opens and creates databases.
    AddDatabase,
}

impl Command {
    /// Only the program that has the file open can do these.
    fn needs_file(&self) -> bool {
        matches!(
            self,
            Self::Go(View::Import)
                | Self::Go(View::Knowledge)
                | Self::NewCollection
                | Self::Rules
                | Self::Rename
                | Self::NewField
                | Self::Indexes
                | Self::Zone
                | Self::WebView
        )
    }
}

#[derive(Default)]
pub struct CommandMenu {
    /// `None` when the menu is closed.
    text: Option<String>,
    selected: usize,
    /// Each opening gets its own movement.
    opened: u64,
}

struct Entry {
    icon: &'static str,
    name: String,
    /// `None` changes the look, which the menu does itself.
    command: Option<Command>,
}

const THEME: &str = "Change between dark and light";
const THEME_OF_SYSTEM: &str = "Use the theme of the system";
const MOTION: &str = "Reduce motion";
const MOTION_ON: &str = "Allow motion";

impl CommandMenu {
    pub fn open(&mut self) {
        self.text = Some(String::new());
        self.selected = 0;
        self.opened += 1;
    }

    /// Opens the menu with its key and shows it. Returns the selected command.
    /// `open` is the collection that the person sees. `has_file` is `false` for a database on another
    /// computer.
    pub fn show(
        &mut self,
        ctx: &Context,
        catalog: &Catalog,
        open: Option<&str>,
        has_file: bool,
        databases: &Tree,
    ) -> Option<Command> {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            if self.text.is_some() { self.text = None } else { self.open() }
        }
        let text = self.text.clone()?;
        if let Some(query) = CitedQuery::pasted(ctx) {
            self.text = None;
            return Some(Command::CitedQuery(query));
        }
        let mut entries = find(catalog, open, databases, &text, is_motion_reduced(ctx));
        entries
            .retain(|entry| has_file || !entry.command.as_ref().is_some_and(Command::needs_file));
        if has_file && cfg!(windows) {
            entries.retain(|entry| !matches!(entry.command, Some(Command::Go(View::LiveViews))));
        }
        self.selected = self.selected.min(entries.len().saturating_sub(1));
        let mut chosen = None;
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) && self.selected + 1 < entries.len() {
                self.selected += 1;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                self.selected = self.selected.saturating_sub(1);
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) && !entries.is_empty() {
                chosen = Some(self.selected);
            }
        });
        let on = appear(ctx, Id::unique(("command menu", self.opened)), 0.16);
        let screen = ctx.content_rect();
        let shade = Area::new(Id::unique("command shade")).order(Order::Foreground);
        let outside = shade.fixed_pos(screen.min).show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
            let color = Color32::from_black_alpha(70).gamma_multiply(on);
            ui.painter().rect_filled(rect, 0.0, color);
            response
        });
        let menu = Area::new(Id::unique("command menu"))
            .order(Order::Tooltip)
            .fixed_pos(pos2(screen.center().x - 300.0, screen.top() + 108.0 + 10.0 * (1.0 - on)));
        menu.show(ctx, |ui| {
            ui.set_opacity(on);
            let p = palette(ui);
            let frame = Frame::new()
                .fill(p.overlay)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(12)
                .shadow(shadow(p, 48))
                .inner_margin(Margin::same(10));
            frame.show(ui, |ui| {
                ui.set_width(580.0);
                chosen = self.show_input(ui, &entries).or(chosen);
            });
        });
        if outside.inner.clicked() || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.text = None;
            return None;
        }
        let entry = entries.into_iter().nth(chosen?)?;
        self.text = None;
        if entry.command.is_none() {
            change_look(ctx, &entry.name);
        }
        entry.command
    }

    fn show_input(&mut self, ui: &mut Ui, entries: &[Entry]) -> Option<usize> {
        let p = palette(ui);
        let text = self.text.as_mut()?;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(
                eframe::egui::RichText::new(icon::MAGNIFYING_GLASS)
                    .family(icons())
                    .size(18.0)
                    .color(p.muted),
            );
            let input = TextEdit::singleline(text)
                .id_salt("command")
                .frame(Frame::NONE)
                .font(FontId::proportional(17.0))
                .hint_text("Go to a collection, type a query with |, or paste a citation")
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(4, 8))
                .align(Align2::LEFT_CENTER);
            let input = ui.add(input);
            if input.changed() {
                self.selected = 0;
            }
            input.request_focus();
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, p.line));
        ui.add_space(8.0);
        let mut chosen = None;
        let is_citation = Citation::is_in(text);
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, entry) in entries.iter().enumerate() {
                let size = vec2(ui.available_width(), 38.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &entry.name));
                // The keys keep the selection while the pointer does not move.
                if response.hovered() && ui.input(|i| i.pointer.is_moving()) {
                    self.selected = i;
                }
                let is_selected = self.selected == i;
                if is_selected {
                    ui.painter().rect_filled(rect, 8.0, p.ink.gamma_multiply(0.07));
                    response.scroll_to_me(None);
                }
                let y = rect.center().y;
                let ink = if is_selected { p.ink } else { p.muted };
                let font = FontId::new(17.0, icons());
                let at = pos2(rect.left() + 21.0, y);
                ui.painter().text(at, Align2::CENTER_CENTER, entry.icon, font, ink);
                let at = pos2(rect.left() + 42.0, y);
                let font = FontId::new(14.0, medium());
                ui.painter().text(at, Align2::LEFT_CENTER, &entry.name, font, p.ink);
                if response.clicked() {
                    chosen = Some(i);
                }
            }
            if entries.is_empty() {
                ui.label(if is_citation { NO_RECORD } else { "Nothing has this name." });
            }
        });
        chosen
    }
}

fn change_look(ctx: &Context, name: &str) {
    if name == THEME {
        let is_dark = ctx.global_style().visuals.dark_mode;
        ctx.set_theme(if is_dark { ThemePreference::Light } else { ThemePreference::Dark });
    } else if name == THEME_OF_SYSTEM {
        ctx.set_theme(ThemePreference::System);
    } else {
        reduce_motion(ctx, name == MOTION);
    }
}

/// The entries that have all the words of the text.
fn find(
    catalog: &Catalog,
    open: Option<&str>,
    databases: &Tree,
    text: &str,
    is_reduced: bool,
) -> Vec<Entry> {
    let entry = |icon, name: String, command| Entry { icon, name, command };
    if Citation::is_in(text) {
        let entry = |it: Citation| {
            let name = format!("Open the cited record {} {}", it.collection, it.id);
            entry(icon::QUOTES, name, Some(Command::Cited(it)))
        };
        return Citation::find(text, catalog).map(entry).into_iter().collect();
    }
    if text.contains('|') {
        let query = text.trim().to_owned();
        let name = format!("Run {query}");
        return vec![entry(icon::PLAY, name, Some(Command::Query(query)))];
    }
    let mut all = Vec::new();
    for collection in &catalog.collections {
        let name = &collection.name;
        for (icon, what, view) in [
            (icon::TABLE, "", View::Records),
            (icon::CHART_LINE_UP, " as charts", View::Charts),
            (icon::CHART_PIE_SLICE, " as a plot", View::Plot),
        ] {
            let command = Command::Open(name.clone(), view);
            all.push(entry(icon, format!("{name}{what}"), Some(command)));
        }
    }
    if let Some(open) = open {
        all.extend([
            entry(icon::SHIELD_CHECK, format!("Rules of {open}"), Some(Command::Rules)),
            entry(icon::PENCIL_SIMPLE, format!("Rename {open} or a field"), Some(Command::Rename)),
            entry(icon::TEXT_COLUMNS, format!("New field in {open}"), Some(Command::NewField)),
            entry(icon::LIGHTNING, format!("Faster searches in {open}"), Some(Command::Indexes)),
        ]);
    }
    for database in &databases.all {
        if !databases.is_shown(database.key) {
            // Without the place, a wrong name could lead to another database.
            let place =
                match database.label.name.is_empty() || database.name.contains(&database.place) {
                    true => String::new(),
                    false => format!(" ({})", database.place),
                };
            let name = format!("Go to the database {}{place}", database.name);
            all.push(entry(icon::DATABASE, name, Some(Command::Database(database.key))));
        }
    }
    let motion = if is_reduced { MOTION_ON } else { MOTION };
    all.extend([
        entry(icon::TERMINAL_WINDOW, "Write a query".into(), Some(Command::Go(View::Query))),
        entry(icon::DOWNLOAD_SIMPLE, "Import a file".into(), Some(Command::Go(View::Import))),
        entry(icon::CLOCK_COUNTER_CLOCKWISE, "History".into(), Some(Command::Go(View::History))),
        entry(icon::GRAPH, "Knowledge".into(), Some(Command::Go(View::Knowledge))),
        entry(icon::BROADCAST, "Live views".into(), Some(Command::Go(View::LiveViews))),
        entry(icon::QUESTION, "Help".into(), Some(Command::Go(View::Help))),
        entry(icon::PLUS, "New collection".into(), Some(Command::NewCollection)),
        entry(icon::GLOBE, "Time zone".into(), Some(Command::Zone)),
        entry(icon::BROWSER, "Open Web view".into(), Some(Command::WebView)),
        entry(icon::MOON, THEME.into(), None),
        entry(icon::CIRCLE_HALF, THEME_OF_SYSTEM.into(), None),
        entry(icon::WIND, motion.into(), None),
        entry(icon::FILE_PLUS, "Add a database".into(), Some(Command::AddDatabase)),
        entry(icon::SIGN_OUT, "Close database".into(), Some(Command::Close)),
    ]);
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let fits = |e: &Entry| words.iter().all(|word| e.name.to_lowercase().contains(word));
    let mut found: Vec<Entry> = all.into_iter().filter(fits).collect();
    // A name that starts with the text comes first.
    let start = words.first().cloned().unwrap_or_default();
    found.sort_by_key(|e| !e.name.to_lowercase().starts_with(&start));
    found
}
