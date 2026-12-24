//! The `import` command.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use lobster_core::Database;
use lobster_import::{Link, Otherwise, Recipe, Step, TabRecipe, column_name, read_tabs, suggest};

use crate::term;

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
    /// Change the records that have the same value in this column, and add the others
    #[arg(long, requires = "into", value_name = "COLUMN")]
    update_by: Option<String>,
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
    import(&db, &recipe, &tabs, &mut out)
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
            update_by: self.update_by.as_deref().map(column_name),
            into: into.to_owned(),
        };
        Ok(Recipe { tabs: vec![tab] })
    }
}

fn import(
    db: &Database,
    recipe: &Recipe,
    tabs: &[lobster_import::Tab],
    out: &mut impl Write,
) -> Result<()> {
    let before = db.read()?;
    let tables = recipe.tables(tabs, before.catalog().zone()?)?;
    let has_text_ids = |table: &lobster_import::Source| {
        table.column("id").is_ok_and(|column| !table.has_valid_ids(column))
    };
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
    }
    if imported.iter().any(|tab| before.catalog().collection(&tab.into).is_err()) {
        write!(out, "{}", crate::describe::text(&db.read()?)?)?;
    }
    for hint in hints {
        writeln!(out, "hint: {hint}")?;
    }
    Ok(())
}
