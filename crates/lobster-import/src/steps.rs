//! The steps that clean a table before the import or the export.
//!
//! A step is one line of text, so that people and agents can read, change and keep it:
//!
//! ```text
//! rename "Order No" to number
//! split name by " " into first, last
//! date placed as day.month.year
//! number total with comma
//! replace status "Pd" with "paid"
//! where total > 0
//! set net = round(total / 1.19, 2)
//! dedupe by number
//! ```

use std::fmt;

use lobster_core::{InputError, Type};

use crate::error::Result;
use crate::read_value::DateOrder;
use crate::words::{Words, quoted};

/// The most columns that one step makes.
const MAX_PARTS: usize = 50;

/// One change of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Removes spaces around all texts. An empty text becomes null.
    Trim,
    /// Gives a column another name.
    Rename {
        /// The column.
        from: String,
        /// The new name.
        to: String,
    },
    /// Removes columns.
    Drop(Vec<String>),
    /// Removes all other columns, and gives these the order of the list.
    Keep(Vec<String>),
    /// Makes several columns from one. The last one gets the rest of the text.
    Split {
        /// The column, which goes away.
        from: String,
        /// The text between the parts.
        by: String,
        /// The new columns.
        into: Vec<String>,
    },
    /// Makes one column from several. Empty parts are left out.
    Join {
        /// The columns, which go away.
        from: Vec<String>,
        /// The text between the parts.
        by: String,
        /// The new column.
        into: String,
    },
    /// Reads texts as dates.
    Date {
        /// The column.
        column: String,
        /// The order of day, month and year.
        order: DateOrder,
        /// What to do with another text.
        or: Otherwise,
    },
    /// Reads texts such as `$1,234.50` as numbers.
    Number {
        /// The column.
        column: String,
        /// The number has a decimal comma, as in `1.234,50`.
        has_comma: bool,
        /// What to do with another text.
        or: Otherwise,
    },
    /// Sets the type of a column.
    Cast {
        /// The column.
        column: String,
        /// The type, or `None` for a choice with the texts of the column.
        ty: Option<Type>,
        /// What to do with a value that does not fit.
        or: Otherwise,
    },
    /// Replaces a value of a column. The complete value must be equal.
    Replace {
        /// The column.
        column: String,
        /// The old text. An empty one stands for null.
        from: String,
        /// The new text. An empty one stands for null.
        to: String,
    },
    /// Calculates a column with an expression of LobsterQuery.
    Set {
        /// The column, which can be new.
        column: String,
        /// The expression.
        expression: String,
    },
    /// Keeps only the rows for which a condition of LobsterQuery is true.
    Where(String),
    /// Keeps the first of the rows with the same values.
    Dedupe(Vec<String>),
}

/// What happens to a value that a step cannot read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Otherwise {
    /// The import stops, and shows the value.
    #[default]
    Error,
    /// The value becomes null.
    Empty,
}

/// The words that start a step, with an example of each.
pub const STEPS: [(&str, &str); 13] = [
    ("trim", "trim"),
    ("rename", r#"rename "Order No" to number"#),
    ("drop", "drop notes, internal_code"),
    ("keep", "keep name, email"),
    ("split", r#"split name by " " into first, last"#),
    ("join", r#"join street, city by ", " into address"#),
    ("date", "date placed as day.month.year"),
    ("number", "number total with comma"),
    ("cast", "cast quantity to int"),
    ("replace", r#"replace status "Pd" with "paid""#),
    ("set", "set net = round(total / 1.19, 2)"),
    ("where", "where total > 0"),
    ("dedupe", "dedupe by email"),
];

impl Step {
    /// Reads one line.
    pub fn read(line: &str) -> Result<Self> {
        let mut words = Words::new(line);
        let first = words.word()?.to_lowercase();
        let Some((_, example)) = STEPS.iter().find(|(name, _)| *name == first) else {
            return Err(InputError::unknown("step", &first, STEPS.map(|(name, _)| name)).into());
        };
        let step = Self::read_rest(&first, &mut words);
        let step = step.and_then(|step| words.end().map(|()| step));
        Ok(step.map_err(|error| match error.hint {
            None => error.hint(format!("for example: {example}")),
            Some(_) => error,
        })?)
    }

    fn read_rest(first: &str, words: &mut Words<'_>) -> std::result::Result<Self, InputError> {
        Ok(match first {
            "trim" => Self::Trim,
            "rename" => {
                let from = words.column()?;
                words.expect("to")?;
                Self::Rename { from, to: words.column()? }
            }
            "drop" => Self::Drop(words.columns()?),
            "keep" => Self::Keep(words.columns()?),
            "split" => {
                let from = words.column()?;
                words.expect("by")?;
                let by = words.text()?;
                words.expect("into")?;
                let into = words.columns()?;
                if by.is_empty() || !(2..=MAX_PARTS).contains(&into.len()) {
                    let error = format!("a split needs a text and 2 to {MAX_PARTS} new columns");
                    return Err(InputError::new(error));
                }
                Self::Split { from, by, into }
            }
            "join" => {
                let from = words.columns()?;
                words.expect("by")?;
                let by = words.text()?;
                words.expect("into")?;
                Self::Join { from, by, into: words.column()? }
            }
            "date" => {
                let column = words.column()?;
                words.expect("as")?;
                let order = words.until_space().parse().map_err(|()| {
                    InputError::new("this is not an order of day, month and year")
                        .hint("write day.month.year, month/day/year or year-month-day")
                })?;
                Self::Date { column, order, or: words.otherwise()? }
            }
            "number" => {
                let column = words.column()?;
                let has_comma = words.eat("with");
                if has_comma {
                    words.expect("comma")?;
                }
                Self::Number { column, has_comma, or: words.otherwise()? }
            }
            "cast" => {
                let column = words.column()?;
                words.expect("to")?;
                let text = words.rest().trim();
                let (ty, or) = match text.strip_suffix("or empty") {
                    Some(ty) => (ty.trim_end(), Otherwise::Empty),
                    None => (text, Otherwise::Error),
                };
                Self::Cast { column, ty: read_type(ty)?, or }
            }
            "replace" => {
                let column = words.column()?;
                let from = words.text()?;
                words.expect("with")?;
                Self::Replace { column, from, to: words.text()? }
            }
            "set" => {
                let column = words.column()?;
                words.expect("=")?;
                Self::Set { column, expression: words.rest().trim().to_owned() }
            }
            "where" => Self::Where(words.rest().trim().to_owned()),
            _ => {
                words.expect("by")?;
                Self::Dedupe(words.columns()?)
            }
        })
    }
}

fn read_type(text: &str) -> std::result::Result<Option<Type>, InputError> {
    if text == "choice" {
        return Ok(None);
    }
    let ty: Type = text.parse()?;
    if matches!(ty, Type::Link(_) | Type::File) {
        return Err(InputError::new(format!("a step cannot make a {ty}"))
            .hint("a link has its own line: link customer to customers by email"));
    }
    Ok(Some(ty))
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trim => f.write_str("trim"),
            Self::Rename { from, to } => write!(f, "rename {from} to {to}"),
            Self::Drop(columns) => write!(f, "drop {}", columns.join(", ")),
            Self::Keep(columns) => write!(f, "keep {}", columns.join(", ")),
            Self::Split { from, by, into } => {
                write!(f, "split {from} by {} into {}", quoted(by), into.join(", "))
            }
            Self::Join { from, by, into } => {
                write!(f, "join {} by {} into {into}", from.join(", "), quoted(by))
            }
            Self::Date { column, order, or } => write!(f, "date {column} as {order}{or}"),
            Self::Number { column, has_comma, or } => {
                let comma = if *has_comma { " with comma" } else { "" };
                write!(f, "number {column}{comma}{or}")
            }
            Self::Cast { column, ty: Some(ty), or } => write!(f, "cast {column} to {ty}{or}"),
            Self::Cast { column, ty: None, or } => write!(f, "cast {column} to choice{or}"),
            Self::Replace { column, from, to } => {
                write!(f, "replace {column} {} with {}", quoted(from), quoted(to))
            }
            Self::Set { column, expression } => write!(f, "set {column} = {expression}"),
            Self::Where(condition) => write!(f, "where {condition}"),
            Self::Dedupe(columns) => write!(f, "dedupe by {}", columns.join(", ")),
        }
    }
}

impl fmt::Display for Otherwise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if *self == Self::Empty { " or empty" } else { "" })
    }
}
