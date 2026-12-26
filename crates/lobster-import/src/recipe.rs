//! A recipe: which tab of a file goes to which collection, and how.
//!
//! It is a text, so that a person can keep it for the file of the next month, and an agent can
//! write it:
//!
//! ```text
//! tab "Customers"
//! trim
//! update by email
//! into customers
//!
//! tab "Orders 2026"
//! header 3
//! date placed as day.month.year
//! link customer to customers by email
//! index status
//! into orders
//! ```

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lobster_core::{Catalog, Database, ID, InputError, Snapshot, Type, Value, Writer, Zone};

use crate::error::{Error, Result};
use crate::keys::Keys;
use crate::plan::Plan;
use crate::source::Source;
use crate::steps::{Otherwise, STEPS, Step};
use crate::tab::Tab;
use crate::words::{Words, quoted};

/// The most bytes of a recipe, and the most tabs in it.
const MAX_LEN: usize = 1 << 20;
const MAX_TABS: usize = 1000;

/// What to do with all tabs of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recipe {
    /// The tabs to import. The other tabs of the file are left out.
    pub tabs: Vec<TabRecipe>,
}

/// What to do with one tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabRecipe {
    /// The name of the tab. An empty one is the only tab of a file.
    pub tab: String,
    /// The number of the row with the names, or `None` to find it.
    pub header: Option<usize>,
    /// The steps that clean the table, in their order.
    pub steps: Vec<Step>,
    /// The columns that link to a collection.
    pub links: Vec<Link>,
    /// The columns that get an index.
    pub indexes: Vec<String>,
    /// The fields that the import can add to a collection that exists. A person must say yes to each
    /// one, because all who can use the collection can use them too.
    pub new_fields: Vec<String>,
    /// A row with the same value in this column as a record changes the record.
    pub update_by: Option<String>,
    /// The collection. The import creates it when it does not exist.
    pub into: String,
}

/// A column that links to records of a collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The column.
    pub column: String,
    /// The collection.
    pub to: String,
    /// The field with the same value as the column, or `None` when the column has record ids.
    pub by: Option<String>,
    /// What to do with a value that no record has.
    pub or: Otherwise,
}

impl Recipe {
    /// Reads a recipe. An error has the number of its line.
    pub fn read(text: &str) -> Result<Self> {
        if text.len() > MAX_LEN {
            return Err(InputError::new("the recipe is too long").into());
        }
        let mut tabs: Vec<TabRecipe> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            read_line(line, &mut tabs)
                .map_err(|source| Error::Recipe { number: i + 1, cause: Box::new(source) })?;
        }
        if tabs.is_empty() {
            return Err(InputError::new("the recipe is empty").into());
        }
        if let Some(tab) = tabs.iter().find(|tab| tab.into.is_empty()) {
            let name =
                if tab.tab.is_empty() { "file".into() } else { format!("tab '{}'", tab.tab) };
            let error = format!("the {name} has no collection");
            return Err(InputError::new(error).hint("add a line: into orders").into());
        }
        Ok(Self { tabs })
    }

    /// Makes the tables that this recipe describes, in the order of the recipe.
    pub fn tables(&self, tabs: &[Tab], zone: Zone) -> Result<Vec<Source>> {
        self.tabs.iter().map(|recipe| recipe.table(tabs, zone)).collect()
    }

    /// The same, but fails when somebody sets `stop`.
    pub fn tables_until(
        &self,
        tabs: &[Tab],
        zone: Zone,
        stop: &Arc<AtomicBool>,
    ) -> Result<Vec<Source>> {
        let one = |recipe: &TabRecipe| recipe.read(tabs, zone, usize::MAX, Some(stop));
        self.tabs.iter().map(one).collect()
    }

    /// Imports all tabs in one transaction.
    ///
    /// `progress` gets the number of records that are done. The import stops without a change
    /// when it returns `false`.
    pub fn run(
        &self,
        db: &Database,
        tables: Vec<Source>,
        progress: impl FnMut(usize) -> bool,
    ) -> Result<Vec<Imported>> {
        self.run_if(db, tables, |_, _| true, progress)
    }

    /// Imports all tabs like [`Recipe::run`], but only when `agrees` returns `true`.
    ///
    /// `agrees` gets the schema and the tables of the import before the first write. Nobody else can
    /// change the schema until the import ends. After `false`, the error is [`Error::Stopped`].
    pub fn run_if(
        &self,
        db: &Database,
        mut tables: Vec<Source>,
        agrees: impl FnOnce(&Catalog, &[Source]) -> bool,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Result<Vec<Imported>> {
        let mut writer = db.write()?;
        if !agrees(writer.catalog(), &tables) {
            return Err(Error::Stopped);
        }
        writer.sign("import", None);
        let before = db.read()?;
        let mut keys = Keys::read(&before, self)?;
        let mut imported = vec![Imported::default(); self.tabs.len()];
        let mut done = 0;
        for i in self.order()? {
            let (recipe, table) = (&self.tabs[i], &mut tables[i]);
            let mut progress = |n| progress(done + n);
            let mut tab = || recipe.fill(&before, &mut writer, table, &mut keys, &mut progress);
            imported[i] = tab().map_err(|source| match source {
                Error::Stopped => Error::Stopped,
                source if recipe.tab.is_empty() => source,
                source => Error::Tab { name: recipe.tab.clone(), cause: Box::new(source) },
            })?;
            done += imported[i].records;
        }
        writer.commit()?;
        Ok(imported)
    }

    /// The collections and fields whose values the links and updates need.
    pub(crate) fn key_names(&self) -> Vec<(String, String)> {
        let mut names = Vec::new();
        for tab in &self.tabs {
            let links = tab.links.iter().filter_map(|link| Some((&link.to, link.by.as_ref()?)));
            let update = tab.update_by.as_ref().map(|column| (&tab.into, column));
            for (collection, field) in links.chain(update) {
                let name = (collection.clone(), field.clone());
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// The tabs in the order of their links: the target of a link must be there first.
    pub(crate) fn order(&self) -> Result<Vec<usize>> {
        let mut order: Vec<usize> = Vec::new();
        while order.len() < self.tabs.len() {
            let waits = |i: usize| {
                let mut links = self.tabs[i].links.iter().filter(|link| link.by.is_some());
                links.any(|link| {
                    let mut others = self.tabs.iter().enumerate();
                    // A tab can link to its own records.
                    others.any(|(o, tab)| o != i && tab.into == link.to && !order.contains(&o))
                })
            };
            let next = (0..self.tabs.len()).find(|i| !order.contains(i) && !waits(*i));
            let Some(next) = next else {
                return Err(InputError::new("the links of the tabs make a circle")
                    .hint("import without one of the links")
                    .into());
            };
            order.push(next);
        }
        Ok(order)
    }
}

/// The result for one tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// The collection.
    pub into: String,
    /// The number of new and changed records.
    pub records: usize,
    /// The number of files in records that another file replaced.
    pub replaced_files: usize,
}

fn read_line(line: &str, tabs: &mut Vec<TabRecipe>) -> Result<()> {
    let mut words = Words::new(line);
    let first = words.word()?.to_lowercase();
    if first == "tab" {
        let tab = words.text()?;
        words.end()?;
        if tabs.len() == MAX_TABS || tabs.iter().any(|known| known.tab == tab) {
            return Err(InputError::new(format!("the tab '{tab}' is there twice")).into());
        }
        tabs.push(TabRecipe { tab, ..TabRecipe::default() });
        return Ok(());
    }
    if tabs.is_empty() {
        // A file with one table needs no name for it.
        tabs.push(TabRecipe::default());
    }
    let Some(tab) = tabs.last_mut() else { return Ok(()) };
    match first.as_str() {
        "header" => {
            let number = words.word()?.parse().ok().filter(|number| *number > 0);
            tab.header = Some(number.ok_or_else(|| InputError::new("header needs a row number"))?);
        }
        "into" => tab.into = words.column()?,
        "index" => {
            for column in words.columns()? {
                // Two lines can name the same column.
                if !tab.indexes.contains(&column) {
                    tab.indexes.push(column);
                }
            }
        }
        "new" => {
            words.expect("fields")?;
            for column in words.columns()? {
                if !tab.new_fields.contains(&column) {
                    tab.new_fields.push(column);
                }
            }
        }
        "update" => {
            words.expect("by")?;
            tab.update_by = Some(words.column()?);
        }
        "link" => {
            let column = words.column()?;
            words.expect("to")?;
            let to = words.column()?;
            let by = if words.eat("by") { Some(words.column()?) } else { None };
            let by = by.filter(|by| by != ID);
            tab.links.push(Link { column, to, by, or: words.otherwise()? });
        }
        _ if STEPS.iter().any(|(name, _)| *name == first) => {
            tab.steps.push(Step::read(line)?);
            return Ok(());
        }
        _ => {
            let others = ["tab", "header", "into", "index", "new", "update", "link"];
            let known = STEPS.iter().map(|(name, _)| *name).chain(others);
            return Err(InputError::unknown("step", &first, known).into());
        }
    }
    Ok(words.end()?)
}

impl TabRecipe {
    /// Finds the tab in a file.
    pub fn find<'t>(&self, tabs: &'t [Tab]) -> Result<&'t Tab> {
        if self.tab.is_empty() && tabs.len() == 1 {
            return Ok(&tabs[0]);
        }
        let found = tabs.iter().find(|tab| tab.name == self.tab);
        found.ok_or_else(|| {
            InputError::unknown("tab", &self.tab, tabs.iter().map(|tab| tab.name.as_str())).into()
        })
    }

    /// Reads the tab and applies the steps.
    pub fn table(&self, tabs: &[Tab], zone: Zone) -> Result<Source> {
        self.preview(tabs, zone, usize::MAX)
    }

    /// Reads at most `most` rows of the tab, and applies the steps to them.
    pub fn preview(&self, tabs: &[Tab], zone: Zone, most: usize) -> Result<Source> {
        self.read(tabs, zone, most, None)
    }

    fn read(
        &self,
        tabs: &[Tab],
        zone: Zone,
        most: usize,
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<Source> {
        let tab = self.find(tabs)?;
        let clean = || {
            let mut source = tab.start(self.header.unwrap_or(tab.header), most)?;
            source.stop = stop.cloned();
            source.clean(&self.steps, zone)?;
            Ok(source)
        };
        clean().map_err(|source| match self.tab.is_empty() {
            true => source,
            false => Error::Tab { name: tab.name.clone(), cause: Box::new(source) },
        })
    }

    /// Writes the table.
    fn fill(
        &self,
        before: &Snapshot,
        writer: &mut Writer<'_>,
        table: &mut Source,
        keys: &mut Keys,
        progress: &mut dyn FnMut(usize) -> bool,
    ) -> Result<Imported> {
        let mut plan = self.plan(writer.catalog(), table)?;
        self.add_fields(writer, &plan)?;
        // The records that a link to the own collection needs are not there yet.
        let (own, others): (Vec<_>, Vec<_>) =
            self.links.iter().partition(|link| link.to == self.into && link.by.is_some());
        for link in others {
            keys.resolve(writer.catalog(), table, link)?;
        }
        let mut late = Vec::new();
        for link in own {
            let mut column = table.clone_column(&link.column)?;
            table.clear_column(&link.column)?;
            column.types[0] = None;
            late.push((link, column));
        }
        let update = match &self.update_by {
            Some(column) if column == ID && table.has_valid_ids(table.column(ID)?) => {
                Some((ID.to_owned(), keys.known(&self.into, ID), before))
            }
            Some(column) => {
                let field = plan.field_mut(table, column)?.name.clone();
                let known = keys.known(&self.into, &field);
                Some((field, known, before))
            }
            None => None,
        };
        let (ids, replaced_files) = plan.fill(writer, table, update, progress)?;
        keys.add(writer.catalog(), &plan, table, &ids)?;
        for (link, mut column) in late {
            keys.resolve(writer.catalog(), &mut column, link)?;
            let name = &plan.field_mut(table, &link.column)?.name;
            let field = writer.catalog().collection(&self.into)?.field(name)?;
            for (id, row) in ids.iter().zip(&column.rows) {
                if let Some(target) = row[0].as_i64() {
                    writer.update(&self.into, *id, &[(field, Value::Int(target))])?;
                }
            }
        }
        Ok(Imported { into: self.into.clone(), records: ids.len(), replaced_files })
    }

    pub(crate) fn plan(&self, catalog: &Catalog, table: &Source) -> Result<Plan> {
        let mut plan = Plan::new(table, &self.into, catalog);
        let known = catalog.collection(&self.into).ok();
        for link in &self.links {
            let field = plan.field_mut(table, &link.column)?;
            let ty = Type::Link(link.to.clone());
            // The import creates this field.
            if known.is_none_or(|known| known.fields.iter().all(|old| old.name != field.name)) {
                field.ty = ty;
            } else if field.ty != ty {
                let error = format!("the field '{}' is not a {ty}", field.name);
                return Err(InputError::new(error).into());
            }
        }
        for column in &self.indexes {
            plan.field_mut(table, column)?.indexed = true;
        }
        Ok(plan)
    }
}

impl fmt::Display for Recipe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, tab) in self.tabs.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{tab}")?;
        }
        Ok(())
    }
}

impl fmt::Display for TabRecipe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.tab.is_empty() {
            writeln!(f, "tab {}", quoted(&self.tab))?;
        }
        if let Some(header) = self.header {
            writeln!(f, "header {header}")?;
        }
        for step in &self.steps {
            writeln!(f, "{step}")?;
        }
        for link in &self.links {
            write!(f, "link {} to {}", link.column, link.to)?;
            if let Some(by) = &link.by {
                write!(f, " by {by}")?;
            }
            writeln!(f, "{}", link.or)?;
        }
        if !self.indexes.is_empty() {
            writeln!(f, "index {}", self.indexes.join(", "))?;
        }
        if !self.new_fields.is_empty() {
            writeln!(f, "new fields {}", self.new_fields.join(", "))?;
        }
        if let Some(column) = &self.update_by {
            writeln!(f, "update by {column}")?;
        }
        writeln!(f, "into {}", self.into)
    }
}
