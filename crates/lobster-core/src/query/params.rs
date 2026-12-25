//! The values for the names in a query: `orders | where status = $status`.
//!
//! A value takes the place of its name after the text is split into tokens. Thus no value can
//! change the meaning of a query, whatever text it has.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value as Json;

use super::ast::{Literal, Span};
use super::lexer::Token;
use crate::error::{ErrorCode, InputError, cut};
use crate::writer::inexact;
use crate::{Type, Value, Zone};

type Result<T> = std::result::Result<T, InputError>;

/// The most values in all lists of a query. A list counts at each place that uses it.
const MAX_LIST: usize = 10_000;
/// The most places that use one parameter.
const MAX_USES: usize = 100;
/// The most bytes of the values at all places. Later steps can copy a value at each place.
const MAX_BYTES: usize = 4 << 20;
/// The most parameters of one query.
const MAX_PARAMS: usize = 1000;
const TYPES: [&str; 11] = [
    "string",
    "int",
    "float",
    "decimal",
    "bool",
    "date",
    "timestamp",
    "appointment",
    "choice",
    "money <currency>",
    "link <collection>",
];

/// The values for the names with a `$` in a query, without the `$`.
#[derive(Clone, Debug, Default)]
pub struct Params(BTreeMap<String, Param>);

#[derive(Clone, Debug)]
enum Param {
    One(Arc<Literal>),
    List(Arc<[Arc<Literal>]>),
}

impl Params {
    /// Adds a value. An earlier value with the same name is replaced.
    pub fn set(&mut self, name: impl Into<String>, value: Value<'static>) {
        self.0.insert(name.into(), Param::One(Arc::new(value.into())));
    }

    /// Adds a list for `field in $name`. It can be empty.
    pub fn set_list(&mut self, name: impl Into<String>, values: Vec<Value<'static>>) {
        self.0.insert(
            name.into(),
            Param::List(values.into_iter().map(|value| Arc::new(value.into())).collect()),
        );
    }

    /// Reads values from JSON. A text, a whole number, `true`, `false`, `null` and a list of them
    /// need no type. Another value is `{"type": "decimal", "value": "12.50"}`. A time without an
    /// offset is a local time of `zone`. The name of a type is the same as in a result.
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
            let place = |error: InputError| error.context(format!("${}", cut(name)));
            let read = |json| one(json, zone).map_err(place);
            let param = match json {
                Json::Array(list) if list.len() > MAX_LIST => {
                    let name = cut(name);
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
        let mut uses: BTreeMap<&str, usize> = self.0.keys().map(|name| (&**name, 0)).collect();
        for (token, span) in tokens.iter() {
            if let Token::Param(name) = token
                && let Some(uses) = uses.get_mut(name.as_str())
            {
                *uses += 1;
                if *uses > MAX_USES {
                    let name = cut(name);
                    let error = format!("the query uses ${name} more than {MAX_USES} times");
                    return Err(InputError::new(error).at(span.clone()));
                }
            }
        }
        self.check_size(&uses)?;
        for (token, span) in tokens {
            let Token::Param(name) = token else { continue };
            *token = match self.0.get(name) {
                Some(Param::One(value)) => Token::Value(Arc::clone(value)),
                Some(Param::List(values)) => Token::List(Arc::clone(values)),
                None => {
                    let error = format!("the query has no value for ${}", cut(name));
                    let error = InputError::new(error);
                    let hint = "send it in the parameters of the query";
                    return Err(error.code(ErrorCode::UnknownName).hint(hint).at(span.clone()));
                }
            };
        }
        match uses.iter().find(|(_, uses)| **uses == 0) {
            None => Ok(()),
            Some((name, _)) => {
                Err(InputError::new(format!("the query does not use ${}", cut(name)))
                    .code(ErrorCode::UnknownName)
                    .hint("remove the parameter, or correct its name"))
            }
        }
    }

    /// Counts the values and their bytes at all places, before there is a copy of one.
    fn check_size(&self, uses: &BTreeMap<&str, usize>) -> Result<()> {
        let (mut listed, mut bytes) = (0_usize, 0_usize);
        for (name, param) in &self.0 {
            let uses = uses.get(name.as_str()).copied().unwrap_or(0);
            let size = match param {
                Param::One(literal) => size(literal),
                Param::List(list) => {
                    listed = listed.saturating_add(uses.saturating_mul(list.len()));
                    list.iter().map(|literal| size(literal)).fold(0, usize::saturating_add)
                }
            };
            bytes = bytes.saturating_add(uses.saturating_mul(size));
        }
        if listed > MAX_LIST {
            let error = format!("the lists of the query have more than {MAX_LIST} values");
            return Err(InputError::new(error).hint("each place that uses a list counts"));
        }
        if bytes > MAX_BYTES {
            let error = format!("the parameters of the query have more than {MAX_BYTES} bytes");
            return Err(InputError::new(error).hint("each place that uses a value counts"));
        }
        Ok(())
    }
}

fn size(literal: &Literal) -> usize {
    match &literal.value {
        Value::Str(text) | Value::Json(text) => text.len(),
        _ => size_of::<Literal>(),
    }
}

fn one(json: &Json, zone: Zone) -> Result<Arc<Literal>> {
    let wrong = |message: &str| InputError::new(message).code(ErrorCode::InvalidValue);
    let value = match json {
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
            let ty = type_named(name)?;
            if matches!(value, Json::Number(_)) && matches!(ty, Type::Decimal | Type::Money(_)) {
                return Err(inexact());
            }
            let value = Value::from_json(value, &ty, zone)?.into_owned();
            let is_partial = matches!(ty, Type::Money(_) | Type::Link(_));
            return Ok(Arc::new(Literal { value, ty: is_partial.then_some(ty) }));
        }
    };
    value.map(|value| Arc::new(value.into()))
}

fn type_named(name: &str) -> Result<Type> {
    let ty = match name {
        // The field that the value is compared with has the list of names.
        "choice" => Ok(Type::String),
        _ if name.starts_with("choice") => Err(()),
        _ => name.parse().map_err(|_| ()),
    };
    match ty {
        Ok(ty) if !matches!(ty, Type::Json | Type::File) => Ok(ty),
        _ => Err(InputError::unknown("type", name, TYPES).public("a value has an unknown type")),
    }
}
