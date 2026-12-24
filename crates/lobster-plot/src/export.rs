//! Writes the numbers of a plot as a CSV file, and makes safe file names.

use std::io::Write;

use lobster_core::{Column, Type, Value};
use lobster_import::{FileKind, TableWriter};

use crate::{Amount, Axis, Group, GroupKind, Kind, Shape, scale};

/// The most characters of a file name, without its end. A disk permits 255 bytes.
const MAX_FILE_NAME: usize = 60;
/// Windows opens a device for these names.
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// How many digits leave the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Numbers {
    /// The rounded numbers of the picture.
    Shown,
    /// All digits. The dialog before the export must show [`Numbers::note`].
    Exact,
}

impl Numbers {
    /// What the file has that the picture does not show.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Shown => None,
            Self::Exact => Some("The file has the exact numbers behind the rounded ones"),
        }
    }

    fn value(self, amount: Amount) -> Value<'static> {
        match self {
            Self::Shown => Value::Float(scale::rounded(amount.to_f64())),
            Self::Exact => amount.value(),
        }
    }
}

/// Writes one line for each number of the plot, and returns the number of lines.
///
/// A text that a program for tables could read as a formula gets a quote before it. A number stays
/// a number, also a negative one. The groups inside `Other` are not in the file, because a [`Shape`] has no
/// names for them.
pub fn write_csv(
    shape: &Shape,
    numbers: Numbers,
    out: impl Write + Send + 'static,
) -> lobster_import::Result<usize> {
    let mut names = match shape.axis {
        Axis::Steps(_) => {
            vec![format!("{} from", shape.x_name), format!("{} to", shape.x_name)]
        }
        _ if shape.kind == Kind::Number => Vec::new(),
        _ => vec![shape.x_name.clone()],
    };
    names.extend(shape.split_name.clone());
    names.push(shape.value_name.clone());
    let columns = names.into_iter().map(|name| Column { name, ty: Type::String }).collect();
    let mut table = TableWriter::new(out, FileKind::Csv, "", columns)?;
    let value = |amount: Option<Amount>| amount.map_or(Value::Null, |a| numbers.value(a));
    for (x, y) in &shape.points {
        table.row(&[numbers.value(*x), numbers.value(*y)])?;
    }
    for series in &shape.series {
        let split = series.group.as_ref().map(name);
        for (i, amount) in series.values.iter().enumerate() {
            let mut row = match shape.axis {
                // The picture shows all digits of the steps.
                Axis::Steps(bins) => vec![bins.edge(i).value(), bins.edge(i + 1).value()],
                _ => shape
                    .groups
                    .get(i)
                    .map(|group| place(shape, group, numbers))
                    .into_iter()
                    .collect(),
            };
            row.extend(split.clone());
            row.push(value(*amount));
            table.row(&row)?;
        }
    }
    for (series, amount) in shape.series.iter().zip(&shape.without_x) {
        let empty = Value::Str("Empty".into());
        let mut row = vec![empty.clone()];
        if let Axis::Steps(_) = shape.axis {
            row.push(empty);
        }
        row.extend(series.group.as_ref().map(name));
        row.push(value(*amount));
        table.row(&row)?;
    }
    table.finish()
}

fn place<'a>(shape: &Shape, group: &'a Group, numbers: Numbers) -> Value<'a> {
    match (group.number, group.kind) {
        // An axis of numbers has rounded marks, and a bar has all digits of its number.
        (Some(number), GroupKind::Value) if shape.axis == Axis::Numbers => numbers.value(number),
        _ => name(group),
    }
}

/// The name of a group: a number of a number field, or safe text.
///
/// [`TableWriter`] leaves a text such as `+46 70 123` or `-5` as it is. A plot is for sharing, so
/// here each text with such a start gets the quote. The writer does not add a second one.
fn name(group: &Group) -> Value<'_> {
    match (group.number, group.kind) {
        (Some(number), GroupKind::Value) => number.value(),
        _ if group.label.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) => {
            Value::Str(format!("'{}", group.label).into())
        }
        _ => Value::Str(group.label.as_str().into()),
    }
}

/// A file name from the title of a plot: no folder, no control characters and no hidden file.
pub fn file_name(title: &str, end: &str) -> String {
    let clean = |c: char| if c.is_alphanumeric() || "-_".contains(c) { c } else { ' ' };
    let text: String = title.chars().take(MAX_FILE_NAME).map(clean).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let name = words.join(" ");
    let is_device = |name: &str| {
        let name = name.to_lowercase();
        let port = name.strip_prefix("com").or_else(|| name.strip_prefix("lpt"));
        DEVICES.contains(&name.as_str()) || port.is_some_and(|n| n.chars().count() == 1)
    };
    let name = if name.is_empty() || is_device(&name) { format!("plot {name}") } else { name };
    format!("{}.{end}", name.trim_end())
}
