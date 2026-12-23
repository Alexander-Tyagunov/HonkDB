//! The `import` command.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use lobster_core::Type;
use lobster_import::{Plan, Source, Target, column_name, suggest_link};

/// The most names in a list of choices.
const MAX_CHOICES: usize = 1000;

#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// A .csv, .json or .jsonl file
    file: PathBuf,
    /// The collection. It is created from the file when it does not exist
    #[arg(long)]
    into: String,
    /// Make a column a link to another collection
    #[arg(long, value_name = "COLUMN=COLLECTION", value_parser = parse_link)]
    link: Vec<(String, String)>,
    /// Make a column a choice. The texts in the file become its list
    #[arg(long, value_name = "COLUMN")]
    choice: Vec<String>,
    /// Add an index to a column
    #[arg(long, value_name = "COLUMN")]
    index: Vec<String>,
}

fn parse_link(text: &str) -> Result<(String, String), String> {
    let (column, target) = text.split_once('=').ok_or("write COLUMN=COLLECTION")?;
    Ok((column_name(column), target.to_owned()))
}

pub fn run(args: &Args) -> Result<()> {
    let source =
        Source::read(&args.file).with_context(|| format!("cannot read {}", args.file.display()))?;
    let db = crate::open(&args.db)?;
    let before = db.read()?;
    let catalog = before.catalog();
    let is_new = catalog.collection(&args.into).is_err();
    if !is_new && !(args.link.is_empty() && args.choice.is_empty()) {
        bail!("--link and --choice work only for a new collection, and '{}' exists", args.into);
    }

    let mut plan = Plan::new(&source, &args.into, catalog);
    for (column, target) in &args.link {
        field(&mut plan, column)?.ty = Type::Link(target.clone());
    }
    for column in &args.choice {
        let column = column_name(column);
        let field = field(&mut plan, &column)?;
        let i = source.names.iter().position(|name| *name == column);
        let choices = i.and_then(|i| source.choices(i, MAX_CHOICES));
        field.ty = Type::Choice(choices.with_context(|| {
            format!(
                "'{column}' cannot be a choice: it needs 1 to {MAX_CHOICES} different texts, each \
                 with at most 100 bytes"
            )
        })?);
    }
    for column in &args.index {
        field(&mut plan, &column_name(column))?.indexed = true;
    }
    if plan.targets.iter().any(|t| matches!(t, Target::Field(f) if f.name == "ext_id")) {
        println!("note: the ids in the file are not positive integers, so they go to 'ext_id'");
    }
    let count = plan.run(&db, &source, |_| true)?;

    println!("imported {count} records into {}", args.into);
    if is_new {
        print!("{}", crate::describe::text(&db.read()?)?);
        for target in &plan.targets {
            if let Target::Field(field) = target
                && let Some(link) = suggest_link(catalog, field)
            {
                println!("hint: '{0}' can be a link: import with --link {0}={link}", field.name);
            }
        }
    }
    Ok(())
}

/// The field that a column of the file goes to.
fn field<'p>(plan: &'p mut Plan, column: &str) -> Result<&'p mut lobster_core::Field> {
    let fields = plan.targets.iter_mut().filter_map(|target| match target {
        Target::Field(field) => Some(field),
        _ => None,
    });
    let mut fields = fields;
    fields
        .find(|field| field.name == column)
        .with_context(|| format!("there is no column '{column}' in the file"))
}
