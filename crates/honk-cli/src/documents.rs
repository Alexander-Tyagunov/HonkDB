//! Each `honk` command in the documents has a command, arguments and options that exist, and each query
//! in the guides has the result that is below it.

use std::path::Path;
use std::{fs, iter};

use clap::{CommandFactory, Parser};
use honk_core::{Database, Error, Field, QueryOptions, Type, Value};

use crate::Args;
use crate::test_dir::TestDir;

/// The words of a shell line. `None` stands for the end of a command.
fn words(line: &str) -> Vec<Option<String>> {
    let (mut words, mut word, mut quote) = (Vec::new(), String::new(), None);
    for c in line.chars().chain(iter::once(' ')) {
        match (c, quote) {
            (_, Some(open)) if c == open => quote = None,
            (_, Some('\'')) => word.push(c),
            ('\'' | '"', None) => quote = Some(c),
            // A command in $( ) inside of a text is a command too.
            ('(', _) if word.ends_with('$') => (word, quote) = (String::new(), None),
            (' ' | '|' | '&' | ';' | ')' | '>', None) => {
                if !word.is_empty() {
                    words.push(Some(std::mem::take(&mut word)));
                }
                if c != ' ' {
                    words.push(None);
                }
            }
            _ => word.push(c),
        }
    }
    words
}

#[test]
#[cfg_attr(not(unix), ignore = "some commands in the documents are only for macOS and Linux")]
fn the_commands_in_the_documents_exist() {
    let known = Args::command();
    let is_command = |name: &str| {
        known
            .get_subcommands()
            .any(|c| c.get_name() == name || c.get_all_aliases().any(|a| a == name))
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = fs::read_dir(root.join("docs")).unwrap().map(|file| file.unwrap().path());
    let mut count = 0;
    for path in files.chain([root.join("README.md")]) {
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for line in text.lines() {
            // The guides also have resources of the cloud with the name "honk".
            let words = words(line);
            for i in 1..words.len() {
                let (Some(program), Some(command)) = (&words[i - 1], &words[i]) else { continue };
                let is_ours = ["honk", "honkdb", "--"].contains(&program.as_str());
                if !is_ours || !is_command(command) {
                    continue;
                }
                let arguments = words[i..].iter().map_while(Clone::clone);
                let result = Args::try_parse_from(iter::once("honk".to_owned()).chain(arguments));
                if let Err(error) = result {
                    panic!("{}: {line}\n{error}", path.display());
                }
                count += 1;
            }
        }
    }
    assert!(count >= 20, "only {count} commands");
}

/// A part of a page: a block of code with its language, or a table with its cells.
enum Part {
    Code(String, String),
    Table(Vec<Vec<String>>),
}

/// The blocks and tables of a page in their order.
fn parts(page: &str) -> Vec<Part> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs").join(page);
    let text = fs::read_to_string(path).unwrap();
    let mut parts = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(language) = line.strip_prefix("```") {
            let code: Vec<_> = lines.by_ref().take_while(|line| *line != "```").collect();
            parts.push(Part::Code(language.to_owned(), code.join("\n")));
        } else if line.starts_with('|') {
            let cells = |line: &str| {
                let line = line.trim_matches('|').replace("\\|", "\0");
                line.split('|').map(|cell| cell.trim().replace('\0', "|")).collect()
            };
            let mut rows = vec![cells(line)];
            while let Some(line) = lines.next_if(|line| line.starts_with('|')) {
                if !line.starts_with("| ---") {
                    rows.push(cells(line));
                }
            }
            parts.push(Part::Table(rows));
        }
    }
    parts
}

/// The columns and rows of a result, as a page shows them.
fn rows(db: &Database, query: &str) -> Vec<Vec<String>> {
    let result = db.query(query, &QueryOptions::default());
    let result = result.unwrap_or_else(|error| panic!("{query}: {error}"));
    let text = |value: &Value<'_>| if value.is_null() { String::new() } else { value.to_string() };
    let rows = result.rows.iter().map(|row| row.iter().map(text).collect());
    iter::once(result.columns.iter().map(|column| column.name.clone()).collect())
        .chain(rows)
        .collect()
}

/// Makes the example shop from the four tables at the start of the guide.
fn example_shop(tables: &[Vec<Vec<String>>]) -> (TestDir, Database) {
    let dir = TestDir::new("guide");
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let link = |to: &str| Type::Link(to.to_owned());
    let (text, exact) = (Type::String, Type::Decimal);
    let shop = [
        ("customers", vec![text.clone(), text.clone(), text.clone(), Type::Date]),
        ("products", vec![text.clone(), text.clone(), exact.clone()]),
        ("orders", vec![link("customers"), text.clone(), Type::Date, exact.clone(), text]),
        ("items", vec![link("orders"), link("products"), Type::Int, exact]),
    ];
    for ((name, types), table) in shop.into_iter().zip(tables) {
        let names = &table[0][1..];
        assert_eq!(names.len(), types.len(), "{name}");
        let fields: Vec<_> =
            names.iter().zip(&types).map(|(name, ty)| Field::new(name, ty.clone())).collect();
        let records: Vec<(u64, Vec<Value<'static>>)> = table[1..]
            .iter()
            .map(|row| {
                let value = |(text, ty): (&String, &Type)| match ty {
                    _ if text.is_empty() => Value::Null,
                    Type::String => Value::Str(text.clone().into()),
                    Type::Date => Value::Date(text.parse().unwrap()),
                    Type::Decimal => Value::Decimal(text.parse().unwrap()),
                    _ => Value::Int(text.parse().unwrap()),
                };
                (row[0].parse().unwrap(), row[1..].iter().zip(&types).map(value).collect())
            })
            .collect();
        db.change(move |w| {
            w.create_collection(name, fields.clone())?;
            for (id, values) in &records {
                w.insert(name, Some(*id), values)?;
            }
            Ok(())
        })
        .unwrap();
    }
    (dir, db)
}

#[test]
fn the_guides_show_the_real_results() {
    let guide = parts("query-guide.md");
    let table = |part: &Part| if let Part::Table(rows) = part { Some(rows.clone()) } else { None };
    let tables: Vec<_> = guide.iter().filter_map(table).take(4).collect();
    let (_dir, db) = example_shop(&tables);
    let mut count = [0; 2];
    for (page, parts) in [("guide", guide), ("mistakes", parts("query-mistakes.md"))] {
        for (i, part) in parts.iter().enumerate() {
            let Part::Code(language, code) = part else { continue };
            match (language.as_str(), parts.get(i + 1)) {
                ("", Some(Part::Table(expected))) => {
                    assert_eq!(rows(&db, code), *expected, "{page}: {code}");
                    count[0] += 1;
                }
                // These use the time of today, and have no result in the page.
                ("", _) => {
                    assert!(
                        code.lines()
                            .all(|line| line.contains("today()") || line.contains(" as of ")),
                        "{page}: {code}"
                    );
                }
                ("wrong", Some(Part::Code(_, expected))) => {
                    let Err(Error::Input(error)) = db.query(code, &QueryOptions::default()) else {
                        panic!("{page}: {code} works")
                    };
                    let hint = error.hint.map(|hint| format!("\n{hint}")).unwrap_or_default();
                    assert_eq!(format!("{}{hint}", error.message), *expected, "{page}: {code}");
                    count[1] += 1;
                }
                ("wrong", _) => panic!("{page}: {code} has no error below it"),
                _ => {}
            }
        }
    }
    assert!(count[0] >= 50 && count[1] >= 15, "{count:?}");
}
