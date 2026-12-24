//! The numbers of a plot as rows, for a table on the screen and for a CSV file.

use std::cmp::Ordering;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use lobster_core::{Column, Type, Value};
use lobster_import::{FileKind, TableWriter, starts_like_formula};

use crate::{Amount, Axis, Group, GroupKind, Kind, Shape, scale};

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

/// Rows with named columns. It has only what a picture shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// The columns. The type says how a screen shows the values.
    pub columns: Vec<Column>,
    /// One value for each column.
    pub rows: Vec<Vec<Value<'static>>>,
}

impl Shape {
    /// One row for each number of the plot. The groups inside `Other` are not there, because a
    /// [`Shape`] has no names for them.
    pub fn table(&self, numbers: Numbers) -> Table {
        let number = |ty: &Type| if numbers == Numbers::Exact { ty.clone() } else { Type::Float };
        let column = |name: &str, ty| Column { name: name.to_owned(), ty };
        let mut columns = match self.axis {
            _ if self.kind == Kind::Number => Vec::new(),
            Axis::Steps(_) => ["from", "to"]
                .map(|end| column(&format!("{} {end}", self.x_name), self.x_type.clone()))
                .into(),
            Axis::Numbers => vec![column(&self.x_name, number(&self.x_type))],
            Axis::Names | Axis::Time(_) => vec![column(&self.x_name, Type::String)],
        };
        columns.extend(self.split_name.as_ref().map(|name| column(name, Type::String)));
        columns.push(column(&self.value_name, number(&self.value_type)));

        let value = |amount: Option<Amount>| amount.map_or(Value::Null, |a| numbers.value(a));
        let point = |(x, y): &(Amount, Amount)| vec![numbers.value(*x), numbers.value(*y)];
        let mut rows: Vec<_> = self.points.iter().map(point).collect();
        // The exact points have their order already.
        if numbers == Numbers::Shown {
            sort_rows(&mut rows);
        }
        for series in &self.series {
            let split = series.group.as_ref().map(name);
            for (i, amount) in series.values.iter().enumerate() {
                let mut row = match self.axis {
                    // The picture shows all digits of the steps.
                    Axis::Steps(bins) => vec![bins.edge(i).value(), bins.edge(i + 1).value()],
                    _ => self.groups.get(i).map(|g| self.place(g, numbers)).into_iter().collect(),
                };
                row.extend(split.clone());
                row.push(value(*amount));
                rows.push(row);
            }
        }
        for (series, amount) in self.series.iter().zip(&self.without_x) {
            let empty = Value::Str("Empty".into());
            let mut row = vec![empty.clone()];
            if let Axis::Steps(_) = self.axis {
                row.push(empty);
            }
            row.extend(series.group.as_ref().map(name));
            row.push(value(*amount));
            rows.push(row);
        }
        Table { columns, rows }
    }

    fn place(&self, group: &Group, numbers: Numbers) -> Value<'static> {
        match (group.number, group.kind) {
            // An axis of numbers has rounded marks, and a bar has all digits of its number.
            (Some(number), GroupKind::Value) if self.axis == Axis::Numbers => numbers.value(number),
            _ => name(group),
        }
    }
}

/// The name of a group: a number of a number field, or text.
fn name(group: &Group) -> Value<'static> {
    match (group.number, group.kind) {
        (Some(number), GroupKind::Value) => number.value(),
        _ => Value::Str(group.label.clone().into()),
    }
}

/// Sorts the rows of single records by their numbers, dates and names. So the order does not tell the
/// order of the records, and rounded rows do not tell the order of the exact numbers.
pub fn sort_rows(rows: &mut [Vec<Value<'static>>]) {
    let compare = |a: &Value<'_>, b: &Value<'_>| match (a, b) {
        (Value::Float(a), Value::Float(b)) => a.total_cmp(b),
        (Value::Date(a), Value::Date(b)) => a.cmp(b),
        (Value::Str(a), Value::Str(b)) => a.cmp(b),
        _ => Ordering::Equal,
    };
    rows.sort_by(|a, b| {
        let values = a.iter().zip(b).map(|(a, b)| compare(a, b));
        values.fold(Ordering::Equal, Ordering::then)
    });
}

impl Table {
    /// Writes a CSV file, and returns the number of rows.
    ///
    /// A text that a program for tables could read as a formula gets a quote before it. A number
    /// stays a number, also a negative one.
    pub fn write_csv(&self, out: impl Write + Send + 'static) -> lobster_import::Result<usize> {
        let mut file = TableWriter::new(out, FileKind::Csv, "", self.columns.clone())?;
        for row in &self.rows {
            let row: Vec<Value<'_>> = row.iter().map(safe).collect();
            file.row(&row)?;
        }
        file.finish()
    }

    /// The same file as a text.
    pub fn csv(&self) -> lobster_import::Result<String> {
        let text = Shared::default();
        self.write_csv(text.clone())?;
        let bytes = std::mem::take(&mut *text.0.lock().unwrap_or_else(PoisonError::into_inner));
        // The writer makes only UTF-8.
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// The writer of a table keeps its output, so this shares the bytes with it.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// [`TableWriter`] leaves a text such as `+46 70 123` or `-5` as it is. A plot is for sharing, so
/// here each text with such a start gets the quote. The writer does not add a second one.
fn safe<'a>(value: &'a Value<'static>) -> Value<'a> {
    match value {
        Value::Str(text) if starts_like_formula(text) => Value::Str(format!("'{text}").into()),
        other => other.clone(),
    }
}
