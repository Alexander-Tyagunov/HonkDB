//! Suggests a recipe for a file from its names and values.

use std::collections::HashSet;

use lobster_core::{Catalog, Collection, ID, Type, Zone};
use serde_json::Value as Json;

use crate::detect::has_extra_zero;
use crate::error::Result;
use crate::plan::{is_name_of, suggest_link};
use crate::read_value::{DateOrder, read_date, read_number};
use crate::recipe::{Link, Recipe, TabRecipe};
use crate::source::{Source, column_name};
use crate::steps::{Otherwise, Step};
use crate::tab::Tab;

/// A column with more different texts is probably not a choice.
const MAX_CHOICES: usize = 12;
/// A choice has the same texts again and again.
const LEAST_REPEAT: usize = 5;
/// Fewer different values can be in another column by accident.
const LEAST_KEYS: usize = 5;

/// A recipe, and what a person must check in it.
#[derive(Debug, Default)]
pub struct Suggestion {
    /// The recipe.
    pub recipe: Recipe,
    /// The questions and remarks.
    pub notes: Vec<Note>,
    /// Steps that only a person can decide about. They are not in the recipe.
    pub offers: Vec<Offer>,
}

/// A step that is possible, but that can be wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The name of the tab.
    pub tab: String,
    /// The column.
    pub column: String,
    /// The step.
    pub step: Step,
}

/// A question or a remark about a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The name of the tab.
    pub tab: String,
    /// The remark.
    pub text: String,
    /// For a column without a field: only the problem, for a program that cannot add fields. The text
    /// also says which line of the recipe adds the field.
    pub problem: Option<String>,
}

/// Suggests a recipe for all tabs of a file.
pub fn suggest(tabs: &[Tab], catalog: &Catalog) -> Result<Suggestion> {
    let mut suggestion = Suggestion::default();
    let mut tables = Vec::new();
    for tab in tabs {
        let mut notes = Vec::new();
        let (recipe, table) = suggest_tab(tab, catalog, &mut notes)?;
        if table.rows.is_empty() {
            continue;
        }
        if tab.errors > 0 {
            let cells = tab.errors;
            notes
                .push(format!("{cells} cells have an Excel error such as #N/A, and are empty now"));
        }
        // The texts have parts of the file, which must not control a terminal.
        let clean = |text: &str| text.replace(char::is_control, " ");
        let note = |text: &String| Note { tab: clean(&tab.name), text: clean(text), problem: None };
        suggestion.notes.extend(notes.iter().map(note));
        suggestion.recipe.tabs.push(recipe);
        tables.push(table);
    }
    // The recipe of a file with one tab has no name for it.
    let names: Vec<String> = suggestion.recipe.tabs.iter().map(|tab| tab.tab.clone()).collect();
    let into: Vec<String> = suggestion.recipe.tabs.iter().map(|tab| tab.into.clone()).collect();
    let keys: Vec<Vec<KeyColumn>> = tables.iter().map(key_columns).collect();
    for (i, recipe) in suggestion.recipe.tabs.iter_mut().enumerate() {
        // The types of an existing collection decide.
        if let Ok(known) = catalog.collection(&recipe.into) {
            recipe.links = known_links(known, &tables[i], &into, &keys);
            for field in recipe.missing_fields(&tables[i], catalog) {
                let (name, ty) = (&field.name, &field.ty);
                let problem = format!("{} has no field '{name}'.", recipe.into);
                let text = format!("{problem} To add it as {ty}, write: new fields {name}");
                let tab = recipe.tab.replace(char::is_control, " ");
                suggestion.notes.push(Note { tab, text, problem: Some(problem) });
            }
            continue;
        }
        for column in 0..tables[i].names.len() {
            if let Some(link) = find_link(&tables[i], column, i, &into, &keys, catalog) {
                recipe.links.push(link);
            }
        }
    }
    remove_circles(&mut suggestion.recipe);
    if let ([_], [recipe]) = (tabs, &mut suggestion.recipe.tabs[..]) {
        // The file of the next month has another name.
        recipe.tab.clear();
    }
    for (i, (tab, table)) in suggestion.recipe.tabs.iter().zip(&tables).enumerate() {
        let known = catalog.collection(&tab.into).ok();
        for (column, name) in table.names.iter().enumerate() {
            let has_type = known.is_some_and(|known| known.field(name).is_ok());
            let is_link = tab.links.iter().any(|link| link.column == *name);
            if !has_type && !is_link && name != ID && has_only_digits(table, column) {
                let (column, or) = (name.clone(), Otherwise::Error);
                let step = Step::Cast { column: column.clone(), ty: Some(Type::Int), or };
                suggestion.offers.push(Offer { tab: names[i].clone(), column, step });
            }
        }
    }
    // A column with few different texts can be a link, so the choices come after the links.
    for (tab, table) in suggestion.recipe.tabs.iter_mut().zip(&tables) {
        if catalog.collection(&tab.into).is_ok() {
            continue;
        }
        for (column, name) in table.names.iter().enumerate() {
            let is_link = tab.links.iter().any(|link| link.column == *name);
            if !is_link && table.detect_type(column) == Type::String && is_choice(table, column) {
                let or = Otherwise::Error;
                tab.steps.push(Step::Cast { column: name.clone(), ty: None, or });
            }
        }
    }
    Ok(suggestion)
}

fn suggest_tab(
    tab: &Tab,
    catalog: &Catalog,
    notes: &mut Vec<String>,
) -> Result<(TabRecipe, Source)> {
    let mut table = tab.source(tab.header)?;
    let mut steps = Vec::new();
    let has_spaces = |cell: &Json| cell.as_str().is_some_and(|text| text.trim().len() < text.len());
    if table.rows.iter().flatten().any(has_spaces) {
        steps.push(Step::Trim);
        table.apply(&Step::Trim, Zone::UTC)?;
    }
    let into = find_collection(tab, &table, catalog);
    for column in 0..table.names.len() {
        if table.detect_type(column) != Type::String {
            continue;
        }
        let name = &table.names[column];
        let step = suggest_number(&table, column).or_else(|| suggest_date(&table, column, notes));
        if let Some(step) = step {
            // A value that the step cannot read must not stop the suggestion.
            let mut changed = table.clone_column(name)?;
            if changed.apply(&step, Zone::UTC).is_ok() {
                table.apply(&step, Zone::UTC)?;
                steps.push(step);
            }
        }
    }
    let header = (tab.header > 1).then_some(tab.header);
    let recipe = TabRecipe { tab: tab.name.clone(), header, steps, into, ..TabRecipe::default() };
    Ok((recipe, table))
}

/// Finds the collection with the name of the tab, or with most of its columns.
fn find_collection(tab: &Tab, table: &Source, catalog: &Catalog) -> String {
    let name = column_name(&tab.name);
    if catalog.collection(&name).is_ok() {
        return name;
    }
    let is_same = |collection: &&Collection| {
        let has_field = |name: &&String| collection.fields.iter().any(|f| f.name == **name);
        let same = table.names.iter().filter(has_field).count();
        let columns = table.names.iter().filter(|name| *name != ID).count();
        same >= 3 && same == columns
    };
    let found = catalog.collections.iter().find(is_same);
    found.map_or(name, |collection| collection.name.clone())
}

fn texts(table: &Source, column: usize) -> impl Iterator<Item = &str> {
    table.rows.iter().filter_map(move |row| row[column].as_str())
}

fn suggest_number(table: &Source, column: usize) -> Option<Step> {
    // A number without a sign for money or thousands is probably a code, because the detection of
    // the type did not take it.
    let mut is_marked = false;
    let mut can_be = [true, true];
    for text in texts(table, column) {
        if has_extra_zero(text) {
            return None;
        }
        for (has_comma, can_be) in [false, true].into_iter().zip(&mut can_be) {
            *can_be &= read_number(text, has_comma).is_some();
        }
        if can_be == [false, false] {
            return None;
        }
        is_marked |= !text.bytes().all(|b| b.is_ascii_digit() || b == b' ');
    }
    let column = table.names[column].clone();
    is_marked.then_some(Step::Number { column, has_comma: !can_be[0], or: Otherwise::Error })
}

/// Returns `true` for texts such as `"981"` in a JSON file. The writer of the file chose a text, and
/// it can be a code or a number.
fn has_only_digits(table: &Source, column: usize) -> bool {
    let is_number =
        |text: &str| !has_extra_zero(text) && text.parse::<i64>().is_ok() && !text.is_empty();
    table.detect_type(column) == Type::String
        && texts(table, column).next().is_some()
        && table.rows.iter().all(|row| match &row[column] {
            Json::Null => true,
            cell => cell.as_str().is_some_and(is_number),
        })
}

fn suggest_date(table: &Source, column: usize, notes: &mut Vec<String>) -> Option<Step> {
    let mut can_be = vec![DateOrder::MonthFirst, DateOrder::DayFirst, DateOrder::YearFirst];
    let mut is_clear = false;
    let mut example = "";
    for text in texts(table, column) {
        can_be.retain(|order| read_date(text, *order).is_some());
        let first = read_date(text, *can_be.first()?);
        // `3/3/2026` and `3 Mar 2026` are the same in all orders.
        if can_be.iter().any(|order| read_date(text, *order) != first) {
            example = text;
        }
        is_clear |= text.contains('/');
    }
    let name = &table.names[column];
    let order = match can_be[..] {
        // `1/2/2026` is probably from the United States, and `1.2.2026` is not.
        [_, DateOrder::DayFirst, ..] if !example.is_empty() && !is_clear => DateOrder::DayFirst,
        [first, ..] => first,
        [] => return None,
    };
    if can_be.len() > 1 && !example.is_empty() {
        let date = read_date(example, order).unwrap_or_default();
        notes.push(format!(
            "'{name}' has dates in two possible orders: '{example}' becomes {date}. Change the \
             order in the step when this is wrong"
        ));
    }
    Some(Step::Date { column: name.clone(), order, or: Otherwise::Error })
}

fn is_choice(table: &Source, column: usize) -> bool {
    let mut different = HashSet::new();
    let mut count = 0;
    for text in texts(table, column) {
        different.insert(text);
        count += 1;
        if different.len() > MAX_CHOICES {
            return false;
        }
    }
    different.len() > 1 && count >= different.len() * LEAST_REPEAT
}

/// A column with a different value in each row.
struct KeyColumn {
    name: String,
    keys: HashSet<String>,
}

fn key_columns(table: &Source) -> Vec<KeyColumn> {
    let mut columns = Vec::new();
    for (i, name) in table.names.iter().enumerate() {
        if !matches!(table.detect_type(i), Type::Int | Type::String) {
            continue;
        }
        let mut keys = HashSet::new();
        let is_key = table.rows.iter().all(|row| match key_text(&row[i]) {
            Some(text) => keys.insert(text),
            None => false,
        });
        if is_key {
            // The import gives an id that is not a number another name.
            let name = if name == ID && !table.has_valid_ids(i) { "ext_id" } else { name };
            columns.push(KeyColumn { name: name.to_owned(), keys });
        }
    }
    columns
}

fn key_text(cell: &Json) -> Option<String> {
    match cell {
        Json::String(text) => Some(text.clone()),
        Json::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Finds the tab, or else the collection, that a column links to.
fn find_link(
    table: &Source,
    column: usize,
    own: usize,
    into: &[String],
    keys: &[Vec<KeyColumn>],
    catalog: &Catalog,
) -> Option<Link> {
    let name = &table.names[column];
    let ty = table.detect_type(column);
    if name == ID || !matches!(ty, Type::Int | Type::String) {
        return None;
    }
    let values: HashSet<String> =
        table.rows.iter().filter_map(|row| key_text(&row[column])).collect();
    if values.is_empty() {
        return None;
    }
    for (other, target) in into.iter().enumerate().filter(|(other, _)| *other != own) {
        let has_name = is_name_of(name, target);
        // Small numbers are in many columns, so the name must fit too.
        let can_link = has_name || ty == Type::String && values.len() >= LEAST_KEYS;
        let key = keys[other].iter().find(|key| values.is_subset(&key.keys));
        // The own keys of a tab are not links, for example the emails of customers.
        let is_own_key = !has_name && keys[own].iter().any(|key| key.name == *name);
        if let Some(key) = key.filter(|_| can_link && !is_own_key) {
            let by = Some(key.name.clone()).filter(|by| by != ID);
            let link = Link { column: name.clone(), to: target.clone(), by, or: Otherwise::Error };
            return Some(link);
        }
    }
    let field = lobster_core::Field::new(name.clone(), ty);
    let to = suggest_link(catalog, &field)?.to_owned();
    // The ids of a file of another program are not the ids of this database.
    let collection = catalog.collection(&to).ok()?;
    let is_id = |text: &String| text.parse::<u64>().is_ok_and(|id| id > 0);
    let is_link = !collection.fields.is_empty() && values.iter().all(is_id);
    is_link.then_some(Link { column: name.clone(), to, by: None, or: Otherwise::Error })
}

/// The columns of an existing collection that are links, with the key in the tabs of this file.
fn known_links(
    collection: &Collection,
    table: &Source,
    into: &[String],
    keys: &[Vec<KeyColumn>],
) -> Vec<Link> {
    let mut links = Vec::new();
    for (i, name) in table.names.iter().enumerate() {
        let field = collection.fields.iter().find(|field| field.name == *name);
        let Some(Type::Link(to)) = field.map(|field| &field.ty) else { continue };
        let values: HashSet<String> =
            table.rows.iter().filter_map(|row| key_text(&row[i])).collect();
        let tabs = into.iter().zip(keys).filter(|(into, _)| *into == to);
        let mut known = tabs.flat_map(|(_, keys)| keys);
        let by = known.find(|key| key.name != ID && values.is_subset(&key.keys));
        if let Some(key) = by {
            let by = Some(key.name.clone());
            let link = Link { column: name.clone(), to: to.clone(), by, or: Otherwise::Error };
            links.push(link);
        }
    }
    links
}

/// Two tabs that link to each other cannot be imported in one step. The earlier tab keeps its
/// link.
fn remove_circles(recipe: &mut Recipe) {
    while recipe.order().is_err() {
        let last = recipe.tabs.iter_mut().rev().find(|tab| !tab.links.is_empty());
        let Some(tab) = last else { return };
        tab.links.pop();
    }
}
