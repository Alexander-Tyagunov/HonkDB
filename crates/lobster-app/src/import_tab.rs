//! One tab of a file in the import: its collection, its steps, its columns and its first rows.

use std::sync::Arc;

use eframe::egui::{
    Align, ComboBox, Context, DragValue, Grid as Lines, Label, Layout, RichText, ScrollArea,
    TextEdit, Ui, UiBuilder,
};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Collection, Field, ID, Type};
use lobster_import::{
    DateOrder, Link, NewField, Otherwise, Plan, Source, Step, Tab, TabRecipe, Target, cell_text,
    column_name,
};

use crate::grid::{Grid, plain};
use crate::import_fields::Consent;
use crate::schema::{CHOICE, type_name};
use crate::steps::StepList;
use crate::task::{Task, finished};
use crate::theme::{icons, note, palette};
use crate::ui::{card, icon_button, is_narrow, problem, tabs};

/// The preview reads only these rows, so that a change in a large file shows its result at once.
const PREVIEW_ROWS: usize = 5_000;
const SAMPLES: usize = 3;
const SAMPLE_LEN: usize = 60;
/// The width of the steps next to the columns.
const STEPS_WIDTH: f32 = 290.0;
const NAME_WIDTH: f32 = 128.0;
const TYPE_WIDTH: f32 = 132.0;
/// The width of all columns of the list, without the first values.
const OTHER_WIDTH: f32 = 542.0;

/// A tab, and what to do with it.
pub struct TabView {
    pub name: String,
    /// The user can leave a tab out.
    pub is_on: bool,
    pub recipe: TabRecipe,
    /// The questions and remarks of the suggestion.
    notes: Vec<String>,
    /// The number of rows in the file.
    file_rows: usize,
    /// JSON has no row with names.
    has_header: bool,
    into: String,
    steps: StepList,
    /// The names of the columns while the user writes them.
    names: Vec<String>,
    part: Part,
    preview: Option<Preview>,
    consent: Consent,
    error: Option<String>,
    loading: Option<Task<Result<Preview, String>>>,
    is_stale: bool,
}

/// What the page shows of a tab.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Columns,
    Rows,
    Steps,
}

/// The first rows after the steps.
struct Preview {
    table: Source,
    plan: Plan,
    /// The type of each column, for the table with the rows.
    types: Vec<Type>,
    /// The fields that the import adds to a collection that exists.
    new_fields: Vec<NewField>,
    /// The same fields, or all fields of a collection that the import creates.
    adds: Vec<Field>,
    /// The table has all rows of the file.
    is_complete: bool,
}

/// A collection that a column can link to: its name and its fields.
pub type LinkTarget = (String, Vec<String>);

impl TabView {
    pub fn new(tab: &Tab, recipe: Option<TabRecipe>, notes: Vec<String>) -> Self {
        let is_on = recipe.is_some();
        let recipe = recipe.unwrap_or_else(|| TabRecipe {
            tab: tab.name.clone(),
            into: column_name(&tab.name),
            ..TabRecipe::default()
        });
        Self {
            name: tab.name.clone(),
            is_on,
            notes,
            file_rows: tab.len(),
            has_header: tab.header > 0,
            into: recipe.into.clone(),
            steps: StepList::new(&recipe.steps),
            recipe: TabRecipe { header: recipe.header.or(Some(tab.header)), ..recipe },
            names: Vec::new(),
            part: Part::Columns,
            preview: None,
            consent: Consent::default(),
            error: None,
            loading: None,
            is_stale: true,
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// The preview is of an older recipe.
    pub fn is_old(&self) -> bool {
        self.is_stale || self.loading.is_some()
    }

    /// The import can start: the preview is of this recipe, and the person said yes to new fields.
    pub fn is_ready(&self, catalog: &Catalog) -> bool {
        let fields = self.preview.as_ref().map_or(&[][..], |preview| &preview.new_fields);
        !self.is_old()
            && self.error.is_none()
            && self.consent.is_given(catalog, &self.recipe.into, fields)
    }

    /// The yes of the person to the new fields.
    pub fn consent(&self) -> Consent {
        self.consent.clone()
    }

    /// This schema with the fields that the first rows of this tab add.
    pub fn after(&self, catalog: &Catalog) -> Catalog {
        let adds = self.preview.as_ref().map_or(&[][..], |preview| &preview.adds);
        catalog.with_fields(&self.recipe.into, adds)
    }

    /// Asks about the fields that all rows give. The preview knows only the first rows.
    pub fn ask(&mut self, fields: Vec<NewField>) {
        if let Some(preview) = &mut self.preview {
            preview.new_fields = fields;
        }
    }

    /// The number of records, and `true` when it is exact.
    pub fn records(&self) -> (usize, bool) {
        match &self.preview {
            Some(preview) if preview.is_complete => (preview.table.rows.len(), true),
            _ => (self.file_rows, false),
        }
    }

    /// The collection as a target for the links of the other tabs.
    pub fn as_target(&self) -> LinkTarget {
        let columns = self.preview.as_ref().map(|preview| preview.table.names.clone());
        (self.recipe.into.clone(), columns.unwrap_or_default())
    }

    /// Reads the first rows again after a change.
    pub fn load(&mut self, ctx: &Context, tabs: &Arc<Vec<Tab>>, catalog: &Catalog) {
        if self.is_stale {
            self.is_stale = false;
            let (tabs, catalog) = (Arc::clone(tabs), catalog.clone());
            let recipe = self.recipe.clone();
            let is_complete = self.file_rows <= PREVIEW_ROWS;
            self.loading =
                Some(Task::start(ctx, move || Preview::new(&recipe, &tabs, &catalog, is_complete)));
        }
        match finished(&mut self.loading) {
            Some(Ok(preview)) => {
                self.names.clone_from(&preview.table.names);
                self.preview = Some(preview);
                self.error = None;
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    fn change(&mut self, recipe: TabRecipe) {
        if recipe.steps != self.recipe.steps {
            self.steps = StepList::new(&recipe.steps);
        }
        self.recipe = recipe;
        self.is_stale = true;
    }

    pub fn show(&mut self, ui: &mut Ui, catalog: &Catalog, targets: &[LinkTarget]) {
        self.show_target(ui, catalog);
        let p = palette(ui);
        for text in &self.notes {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(icon::QUESTION).family(icons()).size(16.0).color(p.live));
                ui.add(Label::new(text).wrap());
            });
        }
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        if let Some(preview) = self.preview.as_ref().filter(|_| !self.is_old()) {
            self.consent.show(ui, catalog, &self.recipe.into, &preview.new_fields);
        }
        ui.add_space(6.0);
        let narrow = is_narrow(ui) || ui.available_width() < STEPS_WIDTH * 2.3;
        let mut parts = vec![
            (Part::Columns, icon::COLUMNS, "Columns"),
            (Part::Rows, icon::TABLE, "First rows"),
        ];
        if narrow {
            parts.push((Part::Steps, icon::LIST_NUMBERS, "Steps"));
        } else if self.part == Part::Steps {
            self.part = Part::Columns;
        }
        ui.horizontal(|ui| {
            tabs(ui, "import part", &parts, &mut self.part);
            if self.is_loading() {
                ui.spinner();
            } else if self.file_rows > PREVIEW_ROWS {
                ui.label(note("From the first 5,000 rows. The import reads all of them", p));
            }
        });
        ui.add_space(6.0);
        let area = ui.available_rect_before_wrap();
        let (mut left, mut right) = (area, area);
        if !narrow {
            left.set_width(area.width() - STEPS_WIDTH - 14.0);
            right.set_left(left.right() + 14.0);
            ui.scope_builder(UiBuilder::new().max_rect(right).id_salt("steps"), |ui| {
                self.show_steps(ui);
            });
        }
        ui.scope_builder(UiBuilder::new().max_rect(left).id_salt("part"), |ui| match self.part {
            Part::Columns => self.show_columns(ui, catalog, targets),
            Part::Rows => self.show_rows(ui),
            Part::Steps => self.show_steps(ui),
        });
        ui.advance_cursor_after_rect(area);
    }

    /// The collection and the row with the names.
    fn show_target(&mut self, ui: &mut Ui, catalog: &Catalog) {
        let p = palette(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label("Import into");
            // In the smallest window, all controls still fit in one row.
            let width = (ui.available_width() - 505.0).clamp(100.0, 180.0);
            ui.add(TextEdit::singleline(&mut self.into).id_salt("into").desired_width(width));
            if !catalog.collections.is_empty() {
                let existing = ComboBox::from_id_salt("existing").selected_text("Existing");
                existing.show_ui(ui, |ui| {
                    for collection in &catalog.collections {
                        let name = &collection.name;
                        ui.selectable_value(&mut self.into, name.clone(), name);
                    }
                });
            }
            let exists = catalog.collection(&self.recipe.into).is_ok();
            let what = if exists { "Adds to this collection" } else { "Creates this collection" };
            ui.label(note(what, p));
            if self.has_header {
                ui.add_space(10.0);
                ui.label("Names in row");
                let mut header = self.recipe.header.unwrap_or(1);
                let input = DragValue::new(&mut header).range(1..=self.file_rows.max(1));
                if ui.add(input).changed() {
                    let recipe = TabRecipe { header: Some(header), ..self.recipe.clone() };
                    self.change(recipe);
                }
            }
        });
        let into = self.into.trim();
        if into != self.recipe.into && !into.is_empty() {
            let recipe = TabRecipe { into: into.to_owned(), ..self.recipe.clone() };
            self.change(recipe);
        }
    }

    fn show_steps(&mut self, ui: &mut Ui) {
        let height = ui.available_height() - 40.0;
        let changed = card(ui, |ui| {
            let area = ScrollArea::vertical().id_salt("steps").max_height(height);
            area.auto_shrink([false, true]).show(ui, |ui| self.steps.show(ui)).inner
        });
        if let Some(steps) = changed.inner {
            self.recipe.steps = steps;
            self.is_stale = true;
        }
    }

    fn show_columns(&mut self, ui: &mut Ui, catalog: &Catalog, targets: &[LinkTarget]) {
        let Some(preview) = &self.preview else { return };
        let muted = palette(ui).muted;
        let mut recipe = self.recipe.clone();
        let height = ui.available_height() - 40.0;
        let names = &mut self.names;
        let sample_width = (ui.available_width() - OTHER_WIDTH).clamp(56.0, 420.0);
        card(ui, |ui| {
            let area = ScrollArea::both().id_salt("columns").max_height(height);
            area.auto_shrink([false, true]).show(ui, |ui| {
                Lines::new("columns").num_columns(5).spacing([12.0, 9.0]).show(ui, |ui| {
                    for name in ["Field", "First values", "Type", "", ""] {
                        ui.colored_label(muted, name);
                    }
                    ui.end_row();
                    let existing = catalog.collection(&recipe.into).ok();
                    for (i, name) in names.iter_mut().enumerate() {
                        let column = ColumnLine { preview, i, existing, targets, sample_width };
                        column.show(ui, name, &mut recipe);
                        ui.end_row();
                    }
                });
            });
        });
        if recipe != self.recipe {
            self.change(recipe);
        }
    }

    fn show_rows(&self, ui: &mut Ui) {
        let Some(preview) = &self.preview else { return };
        let table = &preview.table;
        let names = table.names.iter().map(String::as_str);
        let grid = Grid {
            name: format!("import {}", self.name),
            columns: names.zip(&preview.types).collect(),
            rows: table.rows.len(),
            selected: None,
            sorted: None,
        };
        grid.show(ui, |ui, row, column| {
            plain(ui, cell_text(&table.rows[row][column]).replace('\n', " "));
        });
    }
}

impl Preview {
    fn new(
        recipe: &TabRecipe,
        tabs: &[Tab],
        catalog: &Catalog,
        is_complete: bool,
    ) -> Result<Self, String> {
        let zone = catalog.zone().map_err(|e| e.to_string())?;
        let most = if is_complete { usize::MAX } else { PREVIEW_ROWS };
        let table = recipe.preview(tabs, zone, most).map_err(|e| e.to_string())?;
        let plan = Plan::new(&table, &recipe.into, catalog);
        let ty = |(target, name): (&Target, &String)| {
            if let Some(link) = recipe.links.iter().find(|link| link.column == *name) {
                return Type::Link(link.to.clone());
            }
            match target {
                Target::Field(field) => field.ty.clone(),
                _ => Type::Int,
            }
        };
        let types = plan.targets.iter().zip(&table.names).map(ty).collect();
        let new_fields = recipe.fields_to_add(&table, catalog);
        let adds = recipe.adds(&table, catalog);
        Ok(Self { table, plan, types, new_fields, adds, is_complete })
    }

    /// The first values of a column.
    fn sample(&self, column: usize) -> String {
        let values = self.table.rows.iter().map(|row| &row[column]).filter(|v| !v.is_null());
        let texts: Vec<String> = values.take(SAMPLES).map(cell_text).collect();
        texts.join(", ").replace('\n', " ").chars().take(SAMPLE_LEN).collect()
    }
}

/// One column of the file in the list.
struct ColumnLine<'a> {
    preview: &'a Preview,
    i: usize,
    /// The collection, when it is there before the import.
    existing: Option<&'a Collection>,
    targets: &'a [LinkTarget],
    sample_width: f32,
}

impl ColumnLine<'_> {
    fn show(&self, ui: &mut Ui, name: &mut String, recipe: &mut TabRecipe) {
        let column = &self.preview.table.names[self.i];
        let is_id = self.preview.plan.targets.get(self.i) == Some(&Target::Id);
        self.show_name(ui, name, is_id, recipe);
        let sample = RichText::new(self.preview.sample(self.i)).color(palette(ui).muted);
        let size = [self.sample_width, 28.0];
        ui.allocate_ui_with_layout(size.into(), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(self.sample_width);
            ui.add(Label::new(sample).truncate());
        });
        if is_id {
            ui.label("Record id");
            ui.label("");
        } else {
            self.show_type(ui, recipe);
            ui.horizontal(|ui| self.show_use(ui, recipe));
        }
        if icon_button(ui, icon::X, &format!("Leave out {column}")).clicked() {
            drop_column(recipe, column);
        }
    }

    fn show_name(&self, ui: &mut Ui, name: &mut String, is_id: bool, recipe: &mut TabRecipe) {
        let column = &self.preview.table.names[self.i];
        let Some(existing) = self.existing.filter(|_| !is_id) else {
            // The list gives an input only the width of its header.
            let input = TextEdit::singleline(name).id_salt(("name", self.i));
            let response = ui.add_sized([NAME_WIDTH, 28.0], input);
            let new = column_name(name);
            if response.lost_focus() && new != *column && !name.trim().is_empty() {
                rename(recipe, column, &new);
            }
            return;
        };
        let is_known = existing.fields.iter().any(|field| field.name == *column)
            || self.new_field().is_some();
        let text = if is_known { RichText::new(column) } else { RichText::new("Choose a field") };
        ComboBox::from_id_salt(("field", self.i)).width(NAME_WIDTH).selected_text(text).show_ui(
            ui,
            |ui| {
                for field in &existing.fields {
                    if ui.selectable_label(field.name == *column, &field.name).clicked()
                        && field.name != *column
                    {
                        rename(recipe, column, &field.name);
                    }
                }
            },
        );
    }

    /// The field that the import adds for this column, after a yes.
    fn new_field(&self) -> Option<&NewField> {
        let column = &self.preview.table.names[self.i];
        self.preview.new_fields.iter().find(|field| field.name == *column)
    }

    fn show_type(&self, ui: &mut Ui, recipe: &mut TabRecipe) {
        let (column, ty) = (&self.preview.table.names[self.i], &self.preview.types[self.i]);
        if let Some(existing) = self.existing {
            let known = existing.fields.iter().find(|field| field.name == *column);
            match (known, self.new_field()) {
                (Some(field), _) => ui.label(type_name(&field.ty)),
                (None, Some(field)) => {
                    let text = format!("Will be added: {}", type_name(&field.ty));
                    ui.label(note(text, palette(ui)))
                }
                (None, None) => ui.label(note(format!("'{column}' has no field"), palette(ui))),
            };
            return;
        }
        let picker = ComboBox::from_id_salt(("type", self.i)).width(TYPE_WIDTH);
        picker.selected_text(type_name(ty)).show_ui(ui, |ui| {
            if ui.selectable_label(false, "Find the type").clicked() {
                set_type(recipe, column, None);
            }
            for (name, step) in type_steps(column) {
                if ui.selectable_label(false, name).clicked() {
                    set_type(recipe, column, Some(step));
                }
            }
            for (to, fields) in self.targets {
                if ui.selectable_label(false, format!("Link to {to}")).clicked() {
                    set_type(recipe, column, None);
                    // Texts cannot be record ids, so a text field is the better first guess.
                    let is_id = self.preview.table.has_valid_ids(self.i);
                    let by = fields.iter().find(|field| *field == column || *field != ID);
                    let by = by.filter(|_| !is_id).cloned();
                    let link =
                        Link { column: column.clone(), to: to.clone(), by, or: Otherwise::Error };
                    recipe.links.push(link);
                }
            }
        });
    }

    /// The field that finds the record of a link, or the index, and the key for changes.
    fn show_use(&self, ui: &mut Ui, recipe: &mut TabRecipe) {
        let column = &self.preview.table.names[self.i];
        if let Some(link) = recipe.links.iter_mut().find(|link| link.column == *column) {
            ui.label("by").on_hover_text("The field that finds the record");
            let shown = link.by.clone().unwrap_or_else(|| "record id".into());
            ComboBox::from_id_salt(("by", self.i)).width(94.0).selected_text(shown).show_ui(
                ui,
                |ui| {
                    ui.selectable_value(&mut link.by, None, "record id");
                    let fields = self.targets.iter().find(|(to, _)| *to == link.to);
                    for field in fields.into_iter().flat_map(|(_, fields)| fields) {
                        if field != ID {
                            ui.selectable_value(&mut link.by, Some(field.clone()), field);
                        }
                    }
                },
            );
            return;
        }
        if self.existing.is_none() && self.preview.types[self.i].can_have_index() {
            let mut is_on = recipe.indexes.contains(column);
            let response = ui.checkbox(&mut is_on, "Index");
            if response.on_hover_text("Makes filters and sorts on this field fast").changed() {
                recipe.indexes.retain(|index| index != column);
                if is_on {
                    recipe.indexes.push(column.clone());
                }
            }
        }
        let mut is_key = recipe.update_by.as_ref() == Some(column);
        let hint = "A row with the same value as a record changes that record. Without a key, \
                    each row is a new record";
        if ui.checkbox(&mut is_key, "Key").on_hover_text(hint).changed() {
            recipe.update_by = is_key.then(|| column.clone());
        }
    }
}

/// The types that a column of a file can get, with the step for each.
fn type_steps(column: &str) -> Vec<(&'static str, Step)> {
    let or = Otherwise::Error;
    let column = || column.to_owned();
    let cast = |ty| Step::Cast { column: column(), ty: Some(ty), or };
    let date = |order| Step::Date { column: column(), order, or };
    let number = |has_comma| Step::Number { column: column(), has_comma, or };
    vec![
        ("Text", cast(Type::String)),
        (CHOICE, Step::Cast { column: column(), ty: None, or }),
        ("Money or number, 1,234.50", number(false)),
        ("Money or number, 1.234,50", number(true)),
        ("Whole number", cast(Type::Int)),
        ("Date, day first", date(DateOrder::DayFirst)),
        ("Date, month first", date(DateOrder::MonthFirst)),
        ("Date, year first", date(DateOrder::YearFirst)),
        ("Date and time", cast(Type::Timestamp)),
        ("Yes or no", cast(Type::Bool)),
    ]
}

fn has_type_of(step: &Step, name: &str) -> bool {
    match step {
        Step::Date { column, .. } | Step::Number { column, .. } | Step::Cast { column, .. } => {
            column == name
        }
        _ => false,
    }
}

/// Replaces the step that sets the type of a column. It keeps its place, because a later step can
/// calculate with the column.
fn set_type(recipe: &mut TabRecipe, column: &str, step: Option<Step>) {
    recipe.links.retain(|link| link.column != column);
    let old = recipe.steps.iter().position(|step| has_type_of(step, column));
    match (old, step) {
        (Some(i), Some(step)) => recipe.steps[i] = step,
        (Some(i), None) => drop(recipe.steps.remove(i)),
        (None, Some(step)) => recipe.steps.push(step),
        (None, None) => {}
    }
}

/// Adds a step, and gives the links, the indexes and the key the new name.
fn rename(recipe: &mut TabRecipe, from: &str, to: &str) {
    if let Some(Step::Rename { to: last, .. }) = recipe.steps.last_mut()
        && last == from
    {
        to.clone_into(last);
    } else {
        recipe.steps.push(Step::Rename { from: from.to_owned(), to: to.to_owned() });
    }
    let links = recipe.links.iter_mut().map(|link| &mut link.column);
    for name in links.chain(&mut recipe.indexes).chain(&mut recipe.update_by) {
        if name == from {
            to.clone_into(name);
        }
    }
}

fn drop_column(recipe: &mut TabRecipe, column: &str) {
    if let Some(Step::Drop(columns)) = recipe.steps.last_mut() {
        columns.push(column.to_owned());
    } else {
        recipe.steps.push(Step::Drop(vec![column.to_owned()]));
    }
    recipe.links.retain(|link| link.column != column);
    recipe.indexes.retain(|index| index != column);
    recipe.update_by.take_if(|key| key == column);
}
