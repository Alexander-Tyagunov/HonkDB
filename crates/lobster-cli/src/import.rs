//! Import of CSV, JSON and JSON lines, with type detection.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lobster_core::{Field, ID, Type, Value, clean_name};
use serde_json::{Map, Value as Json};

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
    /// Add an index to a column
    #[arg(long, value_name = "COLUMN")]
    index: Vec<String>,
}

/// The rows of a file. CSV cells are text, and JSON cells keep their type.
struct Rows {
    names: Vec<String>,
    rows: Vec<Vec<Json>>,
    text_only: bool,
}

fn parse_link(text: &str) -> Result<(String, String), String> {
    let (column, target) = text.split_once('=').ok_or("write COLUMN=COLLECTION")?;
    Ok((column_name(column), target.to_owned()))
}

pub fn run(args: &Args) -> Result<()> {
    let mut data =
        read_file(&args.file).with_context(|| format!("cannot read {}", args.file.display()))?;
    rename_foreign_id(&mut data);

    let db = crate::open(&args.db)?;
    let mut writer = db.write()?;
    let is_new = writer.catalog().collection(&args.into).is_err();
    if is_new {
        writer.create_collection(&args.into, detect_fields(&data, &args.link)?)?;
    } else if !args.link.is_empty() {
        bail!("--link works only for a new collection, and '{}' exists", args.into);
    }

    let collection = writer.catalog().collection(&args.into)?.clone();
    let mut targets = Vec::with_capacity(data.names.len());
    for name in &data.names {
        // `None` is the id column.
        targets.push(if name == ID { None } else { Some(collection.field(name)?) });
    }
    let mut values = vec![Value::Null; collection.fields.len()];
    for (i, row) in data.rows.iter().enumerate() {
        let mut id = None;
        let mut insert = || -> lobster_core::Result<u64> {
            for ((cell, target), name) in row.iter().zip(&targets).zip(&data.names) {
                match target {
                    Some(f) => {
                        let converted = Value::from_json(cell, &collection.fields[*f].ty);
                        values[*f] = converted.map_err(|mut error| {
                            error.message = format!("column '{name}': {}", error.message);
                            error
                        })?;
                    }
                    None => id = positive_id(cell),
                }
            }
            writer.insert(&args.into, id, &values)
        };
        insert().with_context(|| format!("record {} of the file", i + 1))?;
    }
    for name in &args.index {
        writer.create_index(&args.into, &column_name(name))?;
    }
    let missing_links = suggest_links(&writer.catalog().collections, &collection);
    writer.commit()?;

    println!("imported {} records into {}", data.rows.len(), args.into);
    if is_new {
        print!("{}", crate::describe::text(&db.read()?)?);
        missing_links.iter().for_each(|hint| println!("{hint}"));
    }
    Ok(())
}

fn read_file(path: &Path) -> Result<Rows> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    match extension.as_str() {
        "csv" => read_csv(path),
        "json" => {
            let json = serde_json::from_reader(BufReader::new(File::open(path)?))?;
            match json {
                Json::Array(records) => from_objects(records),
                Json::Object(_) => from_objects(vec![json]),
                _ => bail!("the file must contain an array of objects"),
            }
        }
        "jsonl" | "ndjson" => {
            let mut records = Vec::new();
            for (i, line) in BufReader::new(File::open(path)?).lines().enumerate() {
                let line = line?;
                if !line.trim().is_empty() {
                    let record = serde_json::from_str(&line);
                    records.push(record.with_context(|| format!("line {}", i + 1))?);
                }
            }
            from_objects(records)
        }
        _ => bail!("the file name must end with .csv, .json or .jsonl"),
    }
}

fn read_csv(path: &Path) -> Result<Rows> {
    let mut reader = csv::Reader::from_path(path)?;
    // Some programs write a byte order mark before the first name.
    let headers = reader.headers()?.clone();
    let names = headers.iter().map(|h| column_name(h.trim_start_matches('\u{feff}'))).collect();
    let cell = |text: &str| if text.is_empty() { Json::Null } else { Json::from(text) };
    let mut rows = Vec::new();
    for record in reader.records() {
        rows.push(record?.iter().map(cell).collect());
    }
    check_names(Rows { names, rows, text_only: true })
}

fn from_objects(records: Vec<Json>) -> Result<Rows> {
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut names = Vec::new();
    let mut rows = Vec::with_capacity(records.len());
    for (i, record) in records.into_iter().enumerate() {
        let Json::Object(object) = record else { bail!("record {} is not an object", i + 1) };
        rows.push(object);
    }
    for key in rows.iter().flat_map(Map::keys) {
        if !positions.contains_key(key) {
            positions.insert(key.clone(), names.len());
            names.push(column_name(key));
        }
    }
    let to_row = |object: Map<String, Json>| {
        let mut row = vec![Json::Null; names.len()];
        for (key, value) in object {
            row[positions[&key]] = value;
        }
        row
    };
    let rows = rows.into_iter().map(to_row).collect();
    check_names(Rows { names, rows, text_only: false })
}

fn check_names(data: Rows) -> Result<Rows> {
    for (i, name) in data.names.iter().enumerate() {
        if data.names[..i].contains(name) {
            bail!("two columns have the name '{name}'");
        }
    }
    Ok(data)
}

fn column_name(text: &str) -> String {
    if text.trim().eq_ignore_ascii_case(ID) { ID.to_owned() } else { clean_name(text) }
}

fn positive_id(cell: &Json) -> Option<u64> {
    let id = match cell {
        Json::String(text) if !has_extra_zero(text) => text.parse().ok(),
        other => other.as_u64(),
    };
    id.filter(|id| *id > 0)
}

/// An id such as `A-17` cannot be a record id. It becomes the field `ext_id`.
/// A record without an id gets a new one.
fn rename_foreign_id(data: &mut Rows) {
    if let Some(at) = data.names.iter().position(|name| name == ID)
        && data.rows.iter().any(|row| !row[at].is_null() && positive_id(&row[at]).is_none())
    {
        println!("note: the ids in the file are not positive integers, so they go to 'ext_id'");
        data.names[at] = "ext_id".to_owned();
    }
}

fn detect_fields(data: &Rows, links: &[(String, String)]) -> Result<Vec<Field>> {
    for (column, _) in links {
        if !data.names.contains(column) {
            bail!("there is no column '{column}' in the file");
        }
    }
    let columns = data.names.iter().enumerate().filter(|(_, name)| *name != ID);
    Ok(columns
        .map(|(i, name)| {
            let link = links.iter().find(|(column, _)| column == name);
            let ty = match link {
                Some((_, target)) => Type::Link(target.clone()),
                None => detect_type(data.rows.iter().map(|row| &row[i]), data.text_only),
            };
            Field::new(name.clone(), ty)
        })
        .collect())
}

/// Finds the most exact type that can hold all cells without a loss.
fn detect_type<'a>(cells: impl Iterator<Item = &'a Json>, text_only: bool) -> Type {
    let mut possible = vec![
        Type::Bool,
        Type::Int,
        Type::Decimal,
        Type::Float,
        Type::Date,
        Type::Timestamp,
        Type::String,
        Type::Json,
    ];
    let mut empty = true;
    for cell in cells.filter(|cell| !cell.is_null()) {
        empty = false;
        possible.retain(|ty| holds(cell, ty, text_only));
        if possible.len() == 1 {
            break;
        }
    }
    if empty { Type::String } else { possible.swap_remove(0) }
}

fn holds(cell: &Json, ty: &Type, text_only: bool) -> bool {
    match (cell, ty) {
        (_, Type::Json) => true,
        // In JSON, "5" is text because the writer chose the quotes.
        (Json::String(text), Type::Bool | Type::Int | Type::Decimal | Type::Float) => {
            text_only && !has_extra_zero(text) && Value::from_text(text, ty).is_ok()
        }
        (Json::String(text), _) => text.is_empty() || Value::from_text(text, ty).is_ok(),
        (Json::Number(n), Type::Decimal) => Value::from_text(&n.to_string(), ty).is_ok(),
        _ => Value::from_json(cell, ty).is_ok(),
    }
}

/// A postal code such as `02134` or a phone number such as `+46...` must stay text.
fn has_extra_zero(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text).as_bytes();
    digits.first() == Some(&b'+') || matches!(digits, [b'0', b'0'..=b'9', ..])
}

/// Finds columns such as `customer_id` that probably link to `customers`.
fn suggest_links(all: &[lobster_core::Collection], new: &lobster_core::Collection) -> Vec<String> {
    let mut hints = Vec::new();
    for field in new.fields.iter().filter(|field| field.ty == Type::Int) {
        let base = field.name.strip_suffix("_id").unwrap_or(&field.name);
        let target = all.iter().find(|c| c.name == base || c.name.strip_suffix('s') == Some(base));
        if let Some(target) = target {
            hints.push(format!(
                "hint: '{0}' can be a link: import with --link {0}={1}",
                field.name, target.name
            ));
        }
    }
    hints
}
