//! The `import` command.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use lobster_core::{Catalog, Database};
use lobster_import::{
    Link, Otherwise, Recipe, Source, Step, TabRecipe, column_name, read_tabs, suggest,
};

use crate::{field, term};

/// Import an Excel, CSV or JSON file as one transaction
///
/// Without --into, --recipe or --yes, the command changes nothing. It prints a recipe for the
/// file: which tab goes to which collection, the steps that clean it, and the links. Save the
/// recipe, change it, and import with --recipe.
#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// A .xlsx, .xlsm, .xls, .csv, .tsv, .json or .jsonl file
    file: PathBuf,
    /// Import with the recipe in this file
    #[arg(long, value_name = "FILE", conflicts_with_all = ["yes", "into"])]
    recipe: Option<PathBuf>,
    /// Import with the suggested recipe
    #[arg(long, conflicts_with = "into")]
    yes: bool,
    /// Import one tab to this collection. It is created when it does not exist
    #[arg(long, value_name = "COLLECTION")]
    into: Option<String>,
    /// The tab for --into, when the file has several
    #[arg(long, requires = "into")]
    tab: Option<String>,
    /// A step for --into, for example --step 'number total with comma'
    #[arg(long, requires = "into")]
    step: Vec<String>,
    /// Make a column a link to another collection. With .FIELD, the column has the values of this
    /// field, and not record ids
    #[arg(long, requires = "into", value_name = "COLUMN=COLLECTION[.FIELD]", value_parser = parse_link)]
    link: Vec<Link>,
    /// Make a column a choice. The texts in the file become its list
    #[arg(long, requires = "into", value_name = "COLUMN")]
    choice: Vec<String>,
    /// Add an index to a column
    #[arg(long, requires = "into", value_name = "COLUMN")]
    index: Vec<String>,
    /// Change the records that have the same value in this column, and add the others. An empty cell
    /// makes the field empty, but never removes a file
    #[arg(long, requires = "into", value_name = "COLUMN")]
    update_by: Option<String>,
    /// Add a field for each column that the collection does not have, without a question. It is for
    /// scripts
    #[arg(long)]
    add_fields: bool,
    /// Do not ask when a role can use the new fields, or works again with them. It is for scripts
    #[arg(long)]
    roles_can_use: bool,
}

fn parse_link(text: &str) -> Result<Link, String> {
    let (column, target) = text.split_once('=').ok_or("write COLUMN=COLLECTION")?;
    let (to, by) = match target.split_once('.') {
        Some((to, by)) => (to, Some(by.to_owned()).filter(|by| by != "id")),
        None => (target, None),
    };
    Ok(Link { column: column_name(column), to: to.to_owned(), by, or: Otherwise::Error })
}

pub fn run(args: &Args) -> Result<()> {
    let file = args.file.display();
    let tabs = read_tabs(&args.file).with_context(|| format!("cannot read {file}"))?;
    let db = crate::open(&args.db)?;
    let mut out = term::out();
    let recipe = if let Some(path) = &args.recipe {
        let text = fs::read_to_string(path);
        Recipe::read(&text.with_context(|| format!("cannot read {}", path.display()))?)?
    } else if let Some(into) = &args.into {
        if tabs.len() > 1 && args.tab.is_none() {
            let names: Vec<_> = tabs.iter().map(|tab| format!("'{}'", tab.name)).collect();
            bail!("the file has several tabs, select one with --tab: {}", names.join(", "));
        }
        args.recipe_for(into, &db)?
    } else {
        let suggestion = suggest(&tabs, db.read()?.catalog())?;
        for note in &suggestion.notes {
            writeln!(out, "# {}: {}", note.tab, note.text)?;
        }
        if !args.yes {
            writeln!(
                out,
                "# Nothing is imported yet. Save this recipe and use --recipe, or use --yes."
            )?;
            write!(out, "{}", suggestion.recipe)?;
            return Ok(());
        }
        suggestion.recipe
    };
    import(&db, recipe, &tabs, args, &mut out)
}

/// The most characters of an example.
const MAX_EXAMPLE: usize = 40;

impl Args {
    /// Asks for each column without a field if the import can add one, and keeps the yes in the recipe.
    fn ask_for_fields(
        &self,
        catalog: &Catalog,
        recipe: &mut TabRecipe,
        table: &Source,
    ) -> Result<()> {
        // An old recipe must not bring back an old name.
        let into = &recipe.into;
        match recipe.renamed_fields(table, catalog).first() {
            Some((old, Some(new))) => bail!(
                "the column '{old}' has no field in {into}: the field was renamed to '{new}'. Change \
                 the recipe, or add this step to it: rename {old} to {new}"
            ),
            Some((old, None)) => bail!(
                "the column '{old}' has no field in {into}: this name was used before, and it belongs \
                 to no field now. Give the column another name with this step: rename {old} to \
                 NEW_NAME"
            ),
            None => {}
        }
        let missing = recipe.missing_fields(table, catalog);
        let mut added = Vec::new();
        for field in missing.iter().filter(|field| !recipe.new_fields.contains(&field.name)) {
            let (name, into) = (&field.name, &recipe.into);
            let mut text =
                format!("{into} has no field '{name}'. It would be: {name}: {}", field.ty);
            if let Some(example) = &field.example {
                let example: String = example.chars().take(MAX_EXAMPLE).collect();
                text.push_str(&format!(", for example '{example}'"));
            }
            if !self.add_fields && !field::ask(&text, "Add it?", "--add-fields")? {
                bail!("the column '{name}' has no field, so nothing was imported");
            }
            added.push(name.clone());
        }
        let has_new = !missing.is_empty();
        if has_new && !self.roles_can_use && !field::agree(catalog, &recipe.into)? {
            bail!("nothing was imported");
        }
        recipe.new_fields.extend(added);
        Ok(())
    }
}

impl Args {
    fn recipe_for(&self, into: &str, db: &Database) -> Result<Recipe> {
        let mut steps = Vec::new();
        for step in &self.step {
            steps.push(Step::read(step)?);
        }
        for column in &self.choice {
            if db.read()?.catalog().collection(into).is_ok() {
                bail!("--choice works only for a new collection, and '{into}' exists");
            }
            steps.push(Step::Cast { column: column_name(column), ty: None, or: Otherwise::Error });
        }
        let tab = TabRecipe {
            tab: self.tab.clone().unwrap_or_default(),
            header: None,
            steps,
            links: self.link.clone(),
            indexes: self.index.iter().map(|column| column_name(column)).collect(),
            new_fields: Vec::new(),
            update_by: self.update_by.as_deref().map(column_name),
            into: into.to_owned(),
        };
        Ok(Recipe { tabs: vec![tab] })
    }
}

fn import(
    db: &Database,
    mut recipe: Recipe,
    tabs: &[lobster_import::Tab],
    args: &Args,
    out: &mut impl Write,
) -> Result<()> {
    let before = db.read()?;
    let tables = recipe.tables(tabs, before.catalog().zone()?)?;
    for (tab, table) in recipe.tabs.iter_mut().zip(&tables) {
        let known = tab.new_fields.len();
        args.ask_for_fields(before.catalog(), tab, table)?;
        if tab.new_fields.len() > known {
            let fields = tab.new_fields.join(", ");
            writeln!(out, "note: a recipe keeps this choice with the line: new fields {fields}")?;
        }
    }
    // A new collection can also have the name that a role needs, so this looks at all tabs.
    let changed = recipe.roles_changed(before.catalog(), &tables);
    if !field::agree_to_roles(&changed, args.roles_can_use)? {
        bail!("nothing was imported");
    }
    let has_text_ids =
        |table: &Source| table.column("id").is_ok_and(|column| !table.has_valid_ids(column));
    let mut hints = Vec::new();
    for (tab, table) in recipe.tabs.iter().zip(&tables) {
        if has_text_ids(table) {
            let note = "the ids in the file are not positive integers, so they go to 'ext_id'";
            writeln!(out, "note: {note}")?;
        }
        if before.catalog().collection(&tab.into).is_ok() {
            continue;
        }
        for column in table.typed_columns() {
            let is_link = tab.links.iter().any(|link| link.column == column.name);
            let field = lobster_core::Field::new(column.name, column.ty);
            if let Some(to) = lobster_import::suggest_link(before.catalog(), &field)
                && !is_link
            {
                hints.push(format!("'{0}' can be a link: import with --link {0}={to}", field.name));
            }
        }
    }
    let imported = recipe.run(db, tables, |_| true)?;
    for tab in &imported {
        writeln!(out, "imported {} records into {}", tab.records, tab.into)?;
        if tab.replaced_files > 0 {
            let files = if tab.replaced_files == 1 { "file" } else { "files" };
            writeln!(out, "replaced {} {files} in {}", tab.replaced_files, tab.into)?;
        }
    }
    if imported.iter().any(|tab| before.catalog().collection(&tab.into).is_err()) {
        write!(out, "{}", crate::describe::text(&db.read()?, true)?)?;
    }
    for hint in hints {
        writeln!(out, "hint: {hint}")?;
    }
    Ok(())
}
