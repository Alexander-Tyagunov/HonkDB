//! Types and values.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::catalog::MAX_NAME;
use crate::error::{ErrorCode, InputError, cut};
use crate::{Appointment, Choices, Currency, Date, Decimal, File, Timestamp, Zone, json_limits};

/// The type of a field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Type {
    /// UTF-8 text.
    String,
    /// A 64-bit signed integer.
    Int,
    /// A 64-bit float.
    Float,
    /// An exact number with nine digits after the point.
    Decimal,
    /// `true` or `false`.
    Bool,
    /// A calendar date.
    Date,
    /// A point in time in UTC.
    Timestamp,
    /// Any JSON value.
    Json,
    /// The id of a record in the named collection.
    Link(String),
    /// One of a fixed list of texts.
    Choice(Choices),
    /// An exact amount of a currency.
    Money(Currency),
    /// A file, such as a photo or a PDF.
    File,
    /// A local time with its time zone.
    Appointment,
}

impl Type {
    /// Returns `false` for a type whose values cannot be compared, sorted or in an index.
    pub fn has_order(&self) -> bool {
        !matches!(self, Self::Json | Self::File)
    }

    /// Returns `false` for a type that cannot have an index. The order of appointments depends on
    /// the time zone rules of the program, and an index must not change with them.
    pub fn can_have_index(&self) -> bool {
        self.has_order() && *self != Self::Appointment
    }

    /// Returns `true` for a day or a time.
    pub fn is_time(&self) -> bool {
        matches!(self, Self::Date | Self::Timestamp | Self::Appointment)
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::String => "string",
            Self::Int => "int",
            Self::Float => "float",
            Self::Decimal => "decimal",
            Self::Bool => "bool",
            Self::Date => "date",
            Self::Timestamp => "timestamp",
            Self::Json => "json",
            Self::File => "file",
            Self::Appointment => "appointment",
            Self::Link(target) => return write!(f, "link {target}"),
            Self::Choice(choices) => return choices.fmt(f),
            Self::Money(currency) => return write!(f, "money {currency}"),
        })
    }
}

impl Type {
    /// The name in an answer. A choice has no list there, because it can be long.
    pub fn short_name(&self) -> String {
        if let Self::Choice(_) = self { "choice".to_owned() } else { self.to_string() }
    }
}

impl From<Type> for String {
    fn from(ty: Type) -> Self {
        match ty {
            Type::Choice(choices) => choices.stored(),
            other => other.to_string(),
        }
    }
}

impl TryFrom<String> for Type {
    type Error = InputError;

    fn try_from(text: String) -> Result<Self, InputError> {
        text.parse()
    }
}

impl FromStr for Type {
    type Err = InputError;

    fn from_str(text: &str) -> Result<Self, InputError> {
        const NAMES: [&str; 13] = [
            "string",
            "int",
            "float",
            "decimal",
            "bool",
            "date",
            "timestamp",
            "json",
            "file",
            "appointment",
            "link <collection>",
            "choice [<name>, <name>]",
            "money <currency>",
        ];
        Ok(match text {
            "string" => Self::String,
            "int" => Self::Int,
            "float" => Self::Float,
            "decimal" => Self::Decimal,
            "bool" => Self::Bool,
            "date" => Self::Date,
            "timestamp" => Self::Timestamp,
            "json" => Self::Json,
            "file" => Self::File,
            "appointment" => Self::Appointment,
            _ if text.starts_with("choice") => Self::Choice(text["choice".len()..].parse()?),
            _ if text.starts_with("money ") => Self::Money(text["money ".len()..].trim().parse()?),
            _ => match text.strip_prefix("link ").map(str::trim) {
                // Many errors show the type, so its name cannot have any length.
                Some(target) if target.len() <= MAX_NAME => Self::Link(target.to_owned()),
                _ => return Err(InputError::unknown("type", text, NAMES)),
            },
        })
    }
}

/// A value. Text borrows from the page or from the query when possible.
#[derive(Clone, Debug, PartialEq)]
pub enum Value<'a> {
    /// No value.
    Null,
    /// A boolean.
    Bool(bool),
    /// An integer, or the id in a link.
    Int(i64),
    /// A float.
    Float(f64),
    /// An exact number.
    Decimal(Decimal),
    /// A date.
    Date(Date),
    /// A point in time.
    Timestamp(Timestamp),
    /// Text.
    Str(Cow<'a, str>),
    /// JSON text.
    Json(Cow<'a, str>),
    /// A choice: its position in the list and its name.
    Choice(u16, Cow<'a, str>),
    /// A file. The content is not in the record.
    File(Box<File>),
    /// A local time with its time zone.
    Appointment(Box<Appointment>),
}

impl<'a> Value<'a> {
    /// Copies borrowed text, so that the value has no lifetime limit.
    pub fn into_owned(self) -> Value<'static> {
        match self {
            Self::Null => Value::Null,
            Self::Bool(v) => Value::Bool(v),
            Self::Int(v) => Value::Int(v),
            Self::Float(v) => Value::Float(v),
            Self::Decimal(v) => Value::Decimal(v),
            Self::Date(v) => Value::Date(v),
            Self::Timestamp(v) => Value::Timestamp(v),
            Self::Str(v) => Value::Str(Cow::Owned(v.into_owned())),
            Self::Json(v) => Value::Json(Cow::Owned(v.into_owned())),
            Self::Choice(i, v) => Value::Choice(i, Cow::Owned(v.into_owned())),
            Self::File(file) => Value::File(file),
            Self::Appointment(v) => Value::Appointment(v),
        }
    }

    /// Makes a cheap copy that borrows the text.
    pub(crate) fn borrow(&self) -> Value<'_> {
        match self {
            Self::Str(v) => Value::Str(Cow::Borrowed(v)),
            Self::Json(v) => Value::Json(Cow::Borrowed(v)),
            Self::Choice(i, v) => Value::Choice(*i, Cow::Borrowed(v)),
            other => other.clone(),
        }
    }

    /// Compares two values. Numbers compare by value, and null comes first.
    pub(crate) fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Decimal(a), Self::Decimal(b)) => a.cmp(b),
            (Self::Int(a), Self::Decimal(b)) => Decimal::from(*a).cmp(b),
            (Self::Decimal(a), Self::Int(b)) => a.cmp(&Decimal::from(*b)),
            (Self::Str(a), Self::Str(b)) | (Self::Json(a), Self::Json(b)) => a.cmp(b),
            // An earlier record can have a text that is not in the list any more.
            (Self::Str(a), Self::Choice(_, b)) | (Self::Choice(_, a), Self::Str(b)) => a.cmp(b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Choice(a, _), Self::Choice(b, _)) => a.cmp(b),
            (Self::Date(a), Self::Date(b)) => a.cmp(b),
            (Self::Timestamp(a), Self::Timestamp(b)) => a.cmp(b),
            (Self::Date(a), Self::Timestamp(b)) => a.midnight().cmp(b),
            (Self::Timestamp(a), Self::Date(b)) => a.cmp(&b.midnight()),
            (Self::Appointment(a), Self::Appointment(b)) => a.compare(b),
            (Self::Appointment(a), Self::Timestamp(b)) => a.moment().cmp(b),
            (Self::Timestamp(a), Self::Appointment(b)) => a.cmp(&b.moment()),
            _ => match (self.as_f64(), other.as_f64()) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                _ => other.is_null().cmp(&self.is_null()),
            },
        }
    }

    /// Returns `true` for null.
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns `true` when a field of type `ty` can store the value.
    pub(crate) fn fits(&self, ty: &Type) -> bool {
        match (ty, self) {
            (_, Self::Null)
            | (Type::String, Self::Str(_))
            | (Type::Int, Self::Int(_))
            | (Type::Decimal, Self::Decimal(_))
            | (Type::Bool, Self::Bool(_))
            | (Type::Date, Self::Date(_))
            | (Type::Timestamp, Self::Timestamp(_))
            | (Type::Json, Self::Json(_))
            | (Type::File, Self::File(_))
            | (Type::Appointment, Self::Appointment(_)) => true,
            (Type::Link(_), Self::Int(id)) => *id > 0,
            (Type::Float, Self::Float(v)) => v.is_finite(),
            (Type::Money(currency), Self::Decimal(amount)) => currency.fits(*amount),
            (Type::Choice(choices), Self::Choice(i, name)) => choices.has(*i, name),
            _ => false,
        }
    }

    /// Returns the number in an int, a float or a decimal.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(v) => Some(*v as f64),
            Self::Float(v) => Some(*v),
            Self::Decimal(v) => Some(v.to_f64()),
            _ => None,
        }
    }

    /// Reads text as a value of type `ty`. Empty text is null, except for strings. A time without
    /// an offset is a local time of `zone`.
    pub fn from_text(text: &'a str, ty: &'a Type, zone: Zone) -> Result<Self, InputError> {
        if text.is_empty() && *ty != Type::String {
            return Ok(Self::Null);
        }
        let value = match ty {
            Type::String => Some(Self::Str(Cow::Borrowed(text))),
            Type::Int | Type::Link(_) => text.parse().ok().map(Self::Int),
            Type::Float => text.parse().ok().filter(|v: &f64| v.is_finite()).map(Self::Float),
            Type::Decimal => text.parse().ok().map(Self::Decimal),
            Type::Money(_) => text.parse().ok().map(Self::Decimal).filter(|v| v.fits(ty)),
            Type::Bool => match text {
                "true" => Some(Self::Bool(true)),
                "false" => Some(Self::Bool(false)),
                _ => None,
            },
            Type::Date => text.parse().ok().map(Self::Date),
            Type::Timestamp => Timestamp::read(text, zone).map(Self::Timestamp),
            Type::Json if serde_json::from_str::<Json>(text).is_ok() => {
                json_limits::check(text)?;
                Some(Self::Json(Cow::Borrowed(text)))
            }
            Type::Json => None,
            Type::Choice(choices) => return choices.find(text),
            Type::Appointment => {
                return Appointment::read(text, zone).map(Box::new).map(Self::Appointment);
            }
            Type::File => return File::from_json(&Json::from(text)).map(Box::new).map(Self::File),
        };
        value.ok_or_else(|| mismatch(&format!("'{}'", cut(text)), ty))
    }

    /// Converts a JSON value to type `ty`, see [`Value::from_text`].
    pub fn from_json(json: &'a Json, ty: &'a Type, zone: Zone) -> Result<Self, InputError> {
        match (json, ty) {
            (Json::Null, _) => Ok(Self::Null),
            (_, Type::File) => File::from_json(json).map(Box::new).map(Self::File),
            (_, Type::Json) => {
                let text = json.to_string();
                json_limits::check(&text)?;
                Ok(Self::Json(Cow::Owned(text)))
            }
            (Json::Bool(v), Type::Bool) => Ok(Self::Bool(*v)),
            (Json::Number(n), Type::Float) => {
                n.as_f64().map(Self::Float).ok_or_else(|| mismatch(&n.to_string(), ty))
            }
            (Json::Number(n), Type::Decimal | Type::Money(_)) => n
                .as_i64()
                .map(Decimal::from)
                .or_else(|| n.as_f64().filter(|v| is_exact(*v)).and_then(Decimal::from_f64))
                .map(Self::Decimal)
                .filter(|v| v.fits(ty))
                .ok_or_else(|| mismatch(&n.to_string(), ty)),
            (Json::Number(n), Type::Int | Type::Link(_)) => {
                n.as_i64().map(Self::Int).ok_or_else(|| mismatch(&n.to_string(), ty))
            }
            // One number has one text, as for an id. A spreadsheet can have 01 or +1, but a program
            // that writes them has an error.
            (Json::String(s), Type::Int | Type::Link(_))
                if s.parse::<i64>().is_ok_and(|v| v.to_string() != *s) =>
            {
                Err(mismatch(&cut(&json.to_string()), ty))
            }
            (Json::String(s), _) => Self::from_text(s, ty, zone),
            _ => Err(mismatch(&cut(&json.to_string()), ty)),
        }
    }

    /// The value of a `json` field, from the text that the client sent for `json`. The text has all
    /// digits of each number, and `json` has only a float for some of them.
    pub(crate) fn from_sent(json: &Json, text: &'a str) -> Result<Self, InputError> {
        if json.is_null() {
            return Ok(Self::Null);
        }
        debug_assert_eq!(serde_json::from_str::<Json>(text).ok().as_ref(), Some(json));
        // It needs no memory, and a wrong text must not get into the file.
        serde_json::from_str::<IgnoredAny>(text)
            .map_err(|_| InputError::new("the text of a json value is not JSON"))?;
        json_limits::check(text)?;
        Ok(Self::Json(Cow::Borrowed(text)))
    }

    /// The same as [`Value::write_json`], but decimals and integers are texts. Many programs read
    /// each JSON number as a float, and that loses digits. An amount has all digits of its currency.
    pub fn write_exact_json(&self, ty: &Type, out: &mut String) {
        match self {
            Self::Decimal(_) | Self::Int(_) => out.push_str(&format!("\"{}\"", self.show(ty))),
            other => other.write_json(out),
        }
    }

    /// Adds the value to `out` as JSON text. Decimals keep all their digits.
    pub fn write_json(&self, out: &mut String) {
        match self {
            Self::Float(v) if !v.is_finite() => out.push_str("null"),
            Self::Date(_) | Self::Timestamp(_) | Self::Appointment(_) => {
                out.push('"');
                out.push_str(&self.to_string());
                out.push('"');
            }
            Self::Str(v) | Self::Choice(_, v) => write_json_text(v, out),
            // Text that is not JSON can only come from a damaged file. It must stay one value.
            Self::Json(v) if serde_json::from_str::<IgnoredAny>(v).is_err() => {
                write_json_text(v, out);
            }
            // JSON has line breaks only between its parts. JSON lines need one line.
            Self::Json(v) => out.extend(v.chars().map(|c| if c.is_control() { ' ' } else { c })),
            Self::File(file) => {
                out.push_str("{\"name\":");
                write_json_text(file.name(), out);
                out.push_str(",\"type\":");
                write_json_text(file.media_type(), out);
                // The hash has only hexadecimal digits.
                let (size, hash) = (file.size(), file.sha256_text());
                out.push_str(&format!(",\"size\":{size},\"sha256\":\"{hash}\"}}"));
            }
            other => out.push_str(&other.to_string()),
        }
    }
}

/// Adds `text` to `out` as a JSON string.
pub fn write_json_text(text: &str, out: &mut String) {
    out.push_str(&Json::from(text).to_string());
}

impl fmt::Display for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(v) => v.fmt(f),
            Self::Int(v) => v.fmt(f),
            // Some programs read `-0` as an integer, which has no sign at zero.
            Self::Float(v) if *v == 0.0 && v.is_sign_negative() => f.write_str("-0.0"),
            Self::Float(v) => v.fmt(f),
            Self::Decimal(v) => v.fmt(f),
            Self::Date(v) => v.fmt(f),
            Self::Timestamp(v) => v.fmt(f),
            Self::Str(v) | Self::Json(v) | Self::Choice(_, v) => v.fmt(f),
            Self::File(file) => file.fmt(f),
            Self::Appointment(v) => v.fmt(f),
        }
    }
}

/// A JSON parser rounds a number to a float. That changes no digit when there are at most 15.
fn is_exact(number: f64) -> bool {
    let text = number.abs().to_string();
    let digits = text.trim_matches(|c| c == '0' || c == '.');
    digits.bytes().filter(u8::is_ascii_digit).count() <= 15
}

fn mismatch(found: &str, ty: &Type) -> InputError {
    // A list of choices can be long.
    let name = ty.to_string();
    let name = cut(&name);
    let error = InputError::new(format!("{found} is not a valid {name}"))
        .public(format!("a value is not a valid {name}"))
        .code(ErrorCode::InvalidValue);
    match ty {
        Type::Date => error.hint("write a date as 2025-01-31"),
        Type::Appointment => error.hint("write it as 2027-05-03T09:00[Europe/Paris]"),
        Type::Timestamp => error.hint("write a timestamp as 2025-01-31T10:30:00Z"),
        Type::Decimal => error.hint("a decimal has at most 9 digits after the point"),
        Type::Money(currency) => error.hint(format!(
            "write only the number, with at most {} digits after the point",
            currency.digits()
        )),
        Type::Bool => error.hint("use true or false"),
        Type::Choice(_) => error.hint("write the name of the choice"),
        Type::Link(target) => error.hint(format!("a link is the id of a record in {target}")),
        _ => error,
    }
}
