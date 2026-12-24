//! The types of an expression: which values can be compared, and constants of another type.

use super::ast::{BinaryOp, Span};
use super::bind::Typed;
use super::expr::{Expr, binary};
use super::functions::{Func, call};
use crate::error::{ErrorCode, InputError};
use crate::{Decimal, Type, Value, Zone};

type Result<T> = std::result::Result<T, InputError>;

/// Makes a binary expression, or calculates it now when both sides are constant.
pub(super) fn fold(op: BinaryOp, l: Expr, r: Expr, ty: Option<Type>, span: &Span) -> Result<Typed> {
    let expr = match (l, r) {
        (Expr::Const(l), Expr::Const(r)) => {
            let value = binary(op, &l, &r).map_err(|error| match error {
                crate::Error::Input(error) => error.at(span.clone()),
                other => InputError::new(other.to_string()),
            })?;
            Expr::Const(value)
        }
        (l, r) => Expr::Binary(op, Box::new(l), Box::new(r)),
    };
    Ok((expr, ty))
}

/// Makes both sides of a comparison comparable. A constant takes the type of the other side.
pub(super) fn unify(left: Typed, right: Typed, span: &Span, zone: Zone) -> Result<(Expr, Expr)> {
    let has_const = matches!(left.0, Expr::Const(_)) || matches!(right.0, Expr::Const(_));
    if has_const
        && let (Some(a), Some(b)) = (&left.1, &right.1)
        && a != b
        && matches!((a, b), (Type::Money(_), Type::Money(_)) | (Type::Link(_), Type::Link(_)))
    {
        // This never tells if a record exists, only that the two types are not the same.
        return Err(InputError::new(format!("cannot compare {a} with {b}"))
            .code(ErrorCode::InvalidValue)
            .hint("the value needs the same type as the field")
            .at(span.clone()));
    }
    let (l, r) = match (left, right) {
        // The value of a trigger is a constant with the type of its field.
        ((Expr::Const(value), from), (r, Some(to)))
            if !matches!(r, Expr::Const(_)) || from == Some(Type::String) && to != Type::String =>
        {
            ((Expr::Const(coerce(value, &to, span, zone)?), from), (r, Some(to)))
        }
        ((l, Some(to)), (Expr::Const(value), from)) => {
            ((l, Some(to.clone())), (Expr::Const(coerce(value, &to, span, zone)?), from))
        }
        sides => sides,
    };
    let ty = |side: &Typed| match &side.0 {
        Expr::Const(value) => type_of(value),
        _ => side.1.clone(),
    };
    let comparable = match (ty(&l), ty(&r)) {
        (None, _) | (_, None) => true,
        (Some(ty), _) | (_, Some(ty)) if !ty.has_order() => {
            return Err(InputError::new(format!("a {ty} field cannot be compared"))
                .hint("select it, or compare it with null")
                .at(span.clone()));
        }
        (Some(a), Some(b)) => {
            let id = |ty: &Type| matches!(ty, Type::Link(_));
            let currencies =
                |a: &Type, b: &Type| matches!((a, b), (Type::Money(_), Type::Money(_)));
            a == b
                || !currencies(&a, &b) && (is_number(&a) || id(&a)) && (is_number(&b) || id(&b))
                || a.is_time() && b.is_time()
        }
    };
    if comparable {
        // A day and a moment compare by the first moment of the day.
        return Ok(match (ty(&l), ty(&r)) {
            (Some(Type::Date), Some(Type::Timestamp | Type::Appointment)) => {
                (start_of_day(l.0, zone), r.0)
            }
            (Some(Type::Timestamp | Type::Appointment), Some(Type::Date)) => {
                (l.0, start_of_day(r.0, zone))
            }
            _ => (l.0, r.0),
        });
    }
    let name = |ty: Option<Type>| ty.map_or("null".to_owned(), |ty| ty.to_string());
    let (a, b) = (name(ty(&l)), name(ty(&r)));
    let mut error = InputError::new(format!("cannot compare {a} with {b}"));
    if a.starts_with("choice") || b.starts_with("choice") {
        error = error.hint("lower(x) makes text from a choice, which you can compare with text");
    } else if a.starts_with("money") && b.starts_with("money") {
        error = error.hint("amounts of two currencies need an exchange rate");
    } else if a == "string" || b == "string" {
        error = error.hint(match a == b || a.starts_with("link") || b.starts_with("link") {
            true => "a link is an id; compare a field of it: customer.name = \"Ada\"",
            false => {
                "use quotes for text, and no quotes for numbers, true and false; in params, give the \
                 type: {\"type\": \"int\", \"value\": \"7\"}"
            }
        });
    }
    Err(error.at(span.clone()))
}

fn start_of_day(date: Expr, zone: Zone) -> Expr {
    match date {
        Expr::Const(date) => Expr::Const(call(Func::Midnight, date, zone).into_owned()),
        date => Expr::Call(Func::Midnight, Box::new(date)),
    }
}

/// Changes a constant to type `to` when this loses nothing.
fn coerce(value: Value<'static>, to: &Type, span: &Span, zone: Zone) -> Result<Value<'static>> {
    Ok(match (&value, to) {
        (Value::Str(text), Type::Date | Type::Timestamp) => {
            // A date field can also be compared with a timestamp text.
            match Value::from_text(text, to, zone) {
                Ok(value) => value.into_owned(),
                Err(error) => match Value::from_text(text, &Type::Timestamp, zone) {
                    Ok(value) => value.into_owned(),
                    Err(_) => return Err(error.at(span.clone())),
                },
            }
        }
        (Value::Str(text), Type::Appointment) => {
            // A text without a zone is a time in the zone of the query, and it can be a day.
            match Value::from_text(text, &Type::Timestamp, zone) {
                Ok(value) => value.into_owned(),
                Err(_) => Value::from_text(text, to, zone)
                    .map_err(|error| error.at(span.clone()))?
                    .into_owned(),
            }
        }
        // An index has moments, and only the moment counts in a comparison.
        (Value::Appointment(v), Type::Timestamp) => Value::Timestamp(v.moment()),
        (Value::Str(name), Type::Choice(choices)) => {
            choices.find(name).map_err(|error| error.at(span.clone()))?.into_owned()
        }
        (Value::Int(v), Type::Decimal | Type::Money(_)) => Value::Decimal(Decimal::from(*v)),
        (Value::Int(_) | Value::Decimal(_), Type::Float) => {
            value.as_f64().map_or(value, Value::Float)
        }
        (Value::Decimal(v), Type::Int | Type::Link(_)) => v.to_int().map_or(value, Value::Int),
        (Value::Date(v), Type::Timestamp) => Value::Timestamp(zone.midnight(*v)),
        _ => value,
    })
}

pub(super) fn type_of(value: &Value<'_>) -> Option<Type> {
    Some(match value {
        // A choice as a constant is from the list of the other side.
        Value::Null | Value::Choice(..) => return None,
        Value::Bool(_) => Type::Bool,
        Value::Int(_) => Type::Int,
        Value::Float(_) => Type::Float,
        Value::Decimal(_) => Type::Decimal,
        Value::Date(_) => Type::Date,
        Value::Timestamp(_) => Type::Timestamp,
        Value::Str(_) => Type::String,
        Value::Json(_) => Type::Json,
        Value::File(_) => Type::File,
        Value::Appointment(_) => Type::Appointment,
    })
}

/// A choice also works as text.
pub(super) fn is_text(ty: Option<&Type>) -> bool {
    matches!(ty, Some(Type::String | Type::Choice(_)))
}

pub(super) fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float | Type::Decimal | Type::Money(_))
}
