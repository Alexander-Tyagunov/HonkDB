//! Applies the steps to a table.

use std::collections::HashSet;
use std::mem;

use lobster_core::{Choices, Column, InputError, RowFormula, Type, Value, Zone};
use serde_json::Value as Json;

use crate::error::{Error, Result};
use crate::read_value::{read_date, read_number};
use crate::source::{Source, check_size};
use crate::steps::{Otherwise, Step};

/// The most names in a list of choices.
const MAX_CHOICES: usize = 1000;
/// The length of a date without a time.
const DATE_LEN: usize = 10;

impl Source {
    /// Applies all steps. An error has the number of its step.
    pub fn clean(&mut self, steps: &[Step], zone: Zone) -> Result<()> {
        for (i, step) in steps.iter().enumerate() {
            self.apply(step, zone).map_err(|source| Error::Step {
                number: i + 1,
                step: step.to_string(),
                cause: Box::new(source),
            })?;
        }
        Ok(())
    }

    /// Applies one step.
    pub fn apply(&mut self, step: &Step, zone: Zone) -> Result<()> {
        match step {
            Step::Trim => self.trim(),
            Step::Rename { from, to } => {
                let column = self.column(from)?;
                if from != to {
                    self.check_new(to)?;
                }
                self.names[column].clone_from(to);
            }
            Step::Drop(columns) => {
                let gone = self.columns(columns)?;
                let kept = (0..self.names.len()).filter(|i| !gone.contains(i));
                self.select(&kept.collect::<Vec<_>>())?;
            }
            Step::Keep(columns) => self.select(&self.columns(columns)?)?,
            Step::Split { from, by, into } => self.split(from, by, into)?,
            Step::Join { from, by, into } => self.join(from, by, into)?,
            Step::Date { column, order, or } => {
                let column = self.column(column)?;
                let mut has_time = false;
                self.each_text(column, *or, "a date in this order", |text| {
                    // Excel already stored some of the cells as dates.
                    let is_ready = Value::from_text(text, &Type::Timestamp, zone).is_ok();
                    let date =
                        if is_ready { Some(text.to_owned()) } else { read_date(text, *order) };
                    has_time |= date.as_ref().is_some_and(|date| date.len() > DATE_LEN);
                    date
                })?;
                self.types[column] = Some(if has_time { Type::Timestamp } else { Type::Date });
            }
            Step::Number { column, has_comma, or } => {
                let column = self.column(column)?;
                let mut units = HashSet::new();
                self.each_text(column, *or, "a number", |text| {
                    let (number, unit) = read_number(text, *has_comma)?;
                    if !unit.is_empty() && !units.contains(&unit) {
                        units.insert(unit);
                    }
                    Some(number)
                })?;
                if units.len() > 1 {
                    let mut units: Vec<_> = units.into_iter().collect();
                    units.sort();
                    let error = format!("the column has several currencies: {}", units.join(", "));
                    return Err(InputError::new(error)
                        .hint("import one currency at a time, with a 'where' step before")
                        .into());
                }
                self.types[column] = Some(self.number_type(column));
            }
            Step::Cast { column, ty, or } => {
                let column = self.column(column)?;
                let ty = match ty {
                    Some(ty) => ty.clone(),
                    None => Type::Choice(self.all_choices(column)?),
                };
                self.cast(column, ty, *or, zone)?;
            }
            Step::Replace { column, from, to } => {
                let column = self.column(column)?;
                for row in &mut self.rows {
                    if is_text(&row[column], from) {
                        row[column] = text_or_null(to);
                    }
                }
                // The new text can have another type.
                self.types[column] = None;
            }
            Step::Set { column, expression } => self.set(column, expression, zone)?,
            Step::Where(condition) => self.filter(condition, zone)?,
            Step::Dedupe(columns) => self.dedupe(&self.columns(columns)?),
        }
        Ok(())
    }

    fn columns(&self, names: &[String]) -> Result<Vec<usize>> {
        names.iter().map(|name| self.column(name)).collect()
    }

    fn check_new(&self, name: &str) -> Result<()> {
        if self.names.iter().any(|known| known == name) {
            let error = InputError::new(format!("there is a column '{name}' already"));
            return Err(error.hint("drop it or use another name").into());
        }
        Ok(())
    }

    fn trim(&mut self) {
        for cell in self.rows.iter_mut().flatten() {
            if let Json::String(text) = cell
                && (text.is_empty() || text.trim().len() < text.len())
            {
                *cell = text_or_null(text.trim());
            }
        }
    }

    /// Keeps the columns at these positions, in this order.
    fn select(&mut self, kept: &[usize]) -> Result<()> {
        if kept.is_empty() {
            return Err(InputError::new("no column is left").into());
        }
        for row in &mut self.rows {
            *row = kept.iter().map(|i| mem::take(&mut row[*i])).collect();
        }
        self.names = kept.iter().map(|i| mem::take(&mut self.names[*i])).collect();
        self.types = kept.iter().map(|i| self.types[*i].take()).collect();
        Ok(())
    }

    fn split(&mut self, from: &str, by: &str, into: &[String]) -> Result<()> {
        let column = self.column(from)?;
        self.exchange(&[column], into, |row| {
            let text = cell_text(&row[column]);
            let mut parts = text.splitn(into.len(), by).map(|part| text_or_null(part.trim()));
            into.iter().map(|_| parts.next().unwrap_or_default()).collect()
        })
    }

    fn join(&mut self, from: &[String], by: &str, into: &str) -> Result<()> {
        let columns = self.columns(from)?;
        self.exchange(&columns, &[into.to_owned()], |row| {
            let parts = columns.iter().map(|column| cell_text(&row[*column]));
            let parts: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
            vec![text_or_null(&parts.join(by))]
        })
    }

    /// Puts new columns in the place of the first of the old ones.
    fn exchange(
        &mut self,
        old: &[usize],
        new: &[String],
        cells: impl Fn(&[Json]) -> Vec<Json>,
    ) -> Result<()> {
        for name in new {
            // A new column can have the name of one that goes away.
            if self.names.iter().position(|known| known == name).is_some_and(|i| !old.contains(&i))
            {
                self.check_new(name)?;
            }
        }
        check_size(self.names.len() + new.len(), self.rows.len())?;
        let at = old.iter().copied().min().unwrap_or_default();
        replace(&mut self.names, old, at, new.to_vec());
        replace(&mut self.types, old, at, vec![None; new.len()]);
        for row in &mut self.rows {
            let cells = cells(row);
            replace(row, old, at, cells);
        }
        Ok(())
    }

    /// Changes each text of a column. Numbers and empty cells stay as they are.
    fn each_text(
        &mut self,
        column: usize,
        or: Otherwise,
        expected: &str,
        mut read: impl FnMut(&str) -> Option<String>,
    ) -> Result<()> {
        for (i, row) in self.rows.iter_mut().enumerate() {
            let Json::String(text) = &row[column] else { continue };
            row[column] = match (read(text), or) {
                (Some(value), _) => Json::String(value),
                (None, Otherwise::Empty) => Json::Null,
                (None, Otherwise::Error) => {
                    return Err(cannot_read(i, &format!("'{text}' is not {expected}")));
                }
            };
        }
        Ok(())
    }

    /// The type of a column that has only numbers and texts of numbers.
    fn number_type(&self, column: usize) -> Type {
        let fits = |ty: &Type| {
            let mut cells = self.rows.iter().map(|row| &row[column]);
            cells.all(|cell| Value::from_json(cell, ty, Zone::UTC).is_ok())
        };
        [Type::Int, Type::Decimal].into_iter().find(fits).unwrap_or(Type::Float)
    }

    fn cast(&mut self, column: usize, ty: Type, or: Otherwise, zone: Zone) -> Result<()> {
        for (i, row) in self.rows.iter_mut().enumerate() {
            let cell = &mut row[column];
            if let Some(changed) = prepare(cell, &ty) {
                *cell = changed;
            }
            if let Err(error) = Value::from_json(cell, &ty, zone) {
                if or == Otherwise::Error {
                    return Err(cannot_read(i, &error.message));
                }
                *cell = Json::Null;
            }
        }
        self.types[column] = Some(ty);
        Ok(())
    }

    fn all_choices(&self, column: usize) -> Result<Choices> {
        let (mut seen, mut names) = (HashSet::new(), Vec::new());
        for text in self.rows.iter().map(|row| cell_text(&row[column])) {
            if !text.is_empty() && seen.insert(text.clone()) {
                names.push(text);
            }
            if names.len() > MAX_CHOICES {
                let error = format!("the column has more than {MAX_CHOICES} different texts");
                return Err(InputError::new(error).into());
            }
        }
        Ok(Choices::new(names)?)
    }

    fn set(&mut self, name: &str, expression: &str, zone: Zone) -> Result<()> {
        let columns = self.typed_columns();
        let formula = RowFormula::new(&columns, expression, zone)?;
        let known = self.names.iter().position(|known| known == name);
        check_size(self.names.len() + usize::from(known.is_none()), self.rows.len())?;
        let runner = formula.runner(self.stop.clone());
        for (i, row) in self.rows.iter_mut().enumerate() {
            let value = values(row, &columns, zone).and_then(|row| Ok(runner.value(&row)?));
            let cell = to_cell(&value.map_err(|error| cannot_read(i, &error.to_string()))?);
            match known {
                Some(column) => row[column] = cell,
                None => row.push(cell),
            }
        }
        let ty = formula.ty().cloned();
        match known {
            Some(column) => self.types[column] = ty,
            None => {
                self.names.push(name.to_owned());
                self.types.push(ty);
            }
        }
        Ok(())
    }

    fn filter(&mut self, condition: &str, zone: Zone) -> Result<()> {
        let columns = self.typed_columns();
        let formula = RowFormula::condition(&columns, condition, zone)?;
        let runner = formula.runner(self.stop.clone());
        let is_kept = |row: &Vec<Json>| -> Result<bool> {
            Ok(runner.is_true(&values(row, &columns, zone)?)?)
        };
        let is_kept: Vec<bool> = self.rows.iter().map(is_kept).collect::<Result<_>>()?;
        let mut is_kept = is_kept.into_iter();
        self.rows.retain(|_| is_kept.next().unwrap_or_default());
        Ok(())
    }

    fn dedupe(&mut self, columns: &[usize]) {
        let mut seen = HashSet::new();
        self.rows.retain(|row| {
            let mut key = String::new();
            for column in columns {
                // The JSON text of the values, so two different rows never have the same key.
                key.push_str(&row[*column].to_string());
                key.push(',');
            }
            // Rows without any of the values are not the same.
            columns.iter().all(|column| row[*column].is_null()) || seen.insert(key)
        });
    }

    /// The names and types of all columns.
    pub fn typed_columns(&self) -> Vec<Column> {
        let names = self.names.iter().enumerate();
        names.map(|(i, name)| Column { name: name.clone(), ty: self.detect_type(i) }).collect()
    }
}

fn replace<T>(items: &mut Vec<T>, old: &[usize], at: usize, new: Vec<T>) {
    let mut new = Some(new);
    for (i, item) in mem::take(items).into_iter().enumerate() {
        if i == at {
            items.extend(new.take().unwrap_or_default());
        }
        if !old.contains(&i) {
            items.push(item);
        }
    }
}

fn values<'r>(row: &'r [Json], columns: &'r [Column], zone: Zone) -> Result<Vec<Value<'r>>> {
    let mut values = Vec::with_capacity(row.len());
    for (cell, column) in row.iter().zip(columns) {
        values.push(Value::from_json(cell, &column.ty, zone)?);
    }
    Ok(values)
}

/// Keeps all digits: a decimal is a text here, and its column has the type.
pub fn to_cell(value: &Value<'_>) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => Json::Bool(*value),
        Value::Int(value) => Json::from(*value),
        Value::Float(value) => Json::from(*value),
        Value::Json(text) => serde_json::from_str(text).unwrap_or_default(),
        Value::File(_) => {
            let mut text = String::new();
            value.write_json(&mut text);
            serde_json::from_str(&text).unwrap_or_default()
        }
        other => Json::from(other.to_string()),
    }
}

/// The text of a cell. Null is an empty one.
pub fn cell_text(cell: &Json) -> String {
    match cell {
        Json::Null => String::new(),
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn is_text(cell: &Json, text: &str) -> bool {
    match cell {
        Json::String(cell) => cell == text,
        other => cell_text(other) == text,
    }
}

fn text_or_null(text: &str) -> Json {
    if text.is_empty() { Json::Null } else { Json::from(text) }
}

/// Changes a cell that means a value of the type, but has another form.
fn prepare(cell: &Json, ty: &Type) -> Option<Json> {
    match (cell, ty) {
        (Json::Null, _) => None,
        (Json::Bool(_) | Json::Number(_), Type::String | Type::Choice(_)) => {
            Some(Json::from(cell.to_string()))
        }
        (_, Type::Bool) => match cell_text(cell).to_lowercase().as_str() {
            "true" | "yes" | "y" | "1" | "x" => Some(Json::Bool(true)),
            "false" | "no" | "n" | "0" => Some(Json::Bool(false)),
            _ => None,
        },
        // `5.0` and `5` are the same number.
        (Json::String(text), Type::Int) => {
            let (whole, fraction) = text.split_once('.')?;
            let is_whole = !whole.is_empty() && fraction.bytes().all(|b| b == b'0');
            is_whole.then(|| Json::from(whole))
        }
        _ => None,
    }
}

/// The number counts from the first row of the data.
fn cannot_read(row: usize, message: &str) -> Error {
    InputError::new(format!("row {}: {message}", row + 1))
        .hint("add 'or empty' to the step, or replace the value first")
        .into()
}
