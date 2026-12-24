//! The values for the names in a query: `orders | where status = $status`.
//!
//! A value takes the place of its name after the text is split into tokens. Thus no value can
//! change the meaning of a query, whatever text it has.

use std::collections::BTreeMap;

use serde_json::Value as Json;

use super::ast::Span;
use super::lexer::Token;
use crate::error::{ErrorCode, InputError};
use crate::{Type, Value, Zone};

type Result<T> = std::result::Result<T, InputError>;

/// The most values in one list.
const MAX_LIST: usize = 10_000;
/// The most parameters of one query.
const MAX_PARAMS: usize = 1000;
const TYPES: [&str; 8] =
    ["string", "int", "float", "decimal", "bool", "date", "timestamp", "appointment"];

/// The values for the names with a `$` in a query, without the `$`.
#[derive(Clone, Debug, Default)]
pub struct Params(BTreeMap<String, Param>);

#[derive(Clone, Debug)]
enum Param {
    One(Value<'static>),
    List(Vec<Value<'static>>),
}

impl Params {
    /// Adds a value. An earlier value with the same name is replaced.
    pub fn set(&mut self, name: impl Into<String>, value: Value<'static>) {
        self.0.insert(name.into(), Param::One(value));
    }

    /// Adds a list for `field in $name`. It can be empty.
    pub fn set_list(&mut self, name: impl Into<String>, values: Vec<Value<'static>>) {
        self.0.insert(name.into(), Param::List(values));
    }

    /// Reads values from JSON. A text, a whole number, `true`, `false`, `null` and a list of them
    /// need no type. Another value is `{"type": "decimal", "value": "12.50"}`. A time without an
    /// offset is a local time of `zone`.
    ///
    /// # Errors
    ///
    /// Returns an error for a number with a fraction without a type, because JSON does not say
    /// how exact it is.
    pub fn from_json(json: &serde_json::Map<String, Json>, zone: Zone) -> Result<Self> {
        if json.len() > MAX_PARAMS {
            return Err(InputError::new(format!("a query has at most {MAX_PARAMS} parameters")));
        }
        let mut params = BTreeMap::new();
        for (name, json) in json {
            let read = |json| one(json, zone).map_err(|error| error.context(format!("${name}")));
            let param = match json {
                Json::Array(list) if list.len() > MAX_LIST => {
                    let message = format!("the list ${name} has more than {MAX_LIST} values");
                    return Err(InputError::new(message));
                }
                Json::Array(list) => Param::List(list.iter().map(read).collect::<Result<_>>()?),
                json => Param::One(read(json)?),
            };
            params.insert(name.clone(), param);
        }
        Ok(Self(params))
    }

    /// Puts the values in the places of their names.
    pub(super) fn fill(&self, tokens: &mut [(Token, Span)]) -> Result<()> {
        let mut unused: Vec<_> = self.0.keys().collect();
        for (token, span) in tokens {
            let Token::Param(name) = token else { continue };
            unused.retain(|other| *other != name);
            *token = match self.0.get(name) {
                Some(Param::One(value)) => Token::Value(value.clone()),
                Some(Param::List(values)) => Token::List(values.clone()),
                None => {
                    let error = InputError::new(format!("the query has no value for ${name}"));
                    let hint = "send it in the parameters of the query";
                    return Err(error.code(ErrorCode::UnknownName).hint(hint).at(span.clone()));
                }
            };
        }
        match unused.first() {
            None => Ok(()),
            Some(name) => Err(InputError::new(format!("the query does not use ${name}"))
                .code(ErrorCode::UnknownName)
                .hint("remove the parameter, or correct its name")),
        }
    }
}

fn one(json: &Json, zone: Zone) -> Result<Value<'static>> {
    let wrong = |message: &str| InputError::new(message).code(ErrorCode::InvalidValue);
    match json {
        Json::Null => Ok(Value::Null),
        Json::Bool(v) => Ok(Value::Bool(*v)),
        Json::String(text) => Ok(Value::Str(text.clone().into())),
        Json::Number(n) => n.as_i64().map(Value::Int).ok_or_else(|| {
            wrong("a number with a fraction needs a type")
                .hint("for example {\"type\": \"decimal\", \"value\": \"12.50\"}")
        }),
        Json::Array(_) => Err(wrong("a list cannot contain a list")),
        Json::Object(object) => {
            let (Some(Json::String(name)), Some(value), 2) =
                (object.get("type"), object.get("value"), object.len())
            else {
                let error = wrong("an object needs a type and a value");
                return Err(
                    error.hint("for example {\"type\": \"date\", \"value\": \"2027-01-31\"}")
                );
            };
            let ty: Type = match TYPES.contains(&name.as_str()) {
                true => name.parse()?,
                false => return Err(InputError::unknown("type", name, TYPES)),
            };
            if matches!(value, Json::Number(_)) && ty == Type::Decimal {
                return Err(wrong("a decimal must be a text, so it keeps all its digits"));
            }
            Ok(Value::from_json(value, &ty, zone)?.into_owned())
        }
    }
}
