//! The functions of LobsterQuery: their types and their results.

use super::ast::{Name, Span};
use super::expr::{Expr, overflow};
use super::types::{is_number, is_text};
use crate::error::InputError;
use crate::{Appointment, Date, Timestamp, Type, Value, Zone};

/// All names, for the hint after a wrong name.
const FUNCTIONS: [&str; 14] = [
    "lower",
    "upper",
    "year",
    "quarter",
    "month",
    "week",
    "weekday",
    "date",
    "add_months",
    "workdays",
    "round",
    "today",
    "now",
    "has",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Func {
    Lower,
    Upper,
    Year,
    Quarter,
    Month,
    Week,
    Weekday,
    Date,
    /// The day of a timestamp in another zone than the one of the query.
    DateIn(Zone),
    /// The first moment of a day.
    Midnight,
    Round(u32),
}

/// A move of a date or a timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Days of a timestamp: the local time stays the same, also after a clock change.
    Days,
    Months,
    /// From Monday to Friday.
    Workdays,
}

/// Checks the arguments of a function.
pub(super) fn bind(
    name: &Name,
    args: Vec<(Expr, Option<Type>)>,
    span: &Span,
    zone: Zone,
) -> Result<(Expr, Option<Type>), InputError> {
    let lower = name.text.to_lowercase();
    if !FUNCTIONS.contains(&lower.as_str()) {
        return Err(InputError::unknown("function", &name.text, FUNCTIONS).at(name.span.clone()));
    }
    let wrong = |hint: &str| {
        let error = InputError::new(format!("wrong arguments for {lower}")).at(span.clone());
        Err(if hint.is_empty() { error } else { error.hint(hint) })
    };
    let mut args = args.into_iter();
    let (first, second, more) = (args.next(), args.next(), args.next());
    let Some((mut arg, mut ty)) = first.filter(|_| more.is_none()) else { return wrong("") };
    if !matches!(lower.as_str(), "lower" | "upper" | "round")
        && let Expr::Const(Value::Str(text)) = &arg
        && let Ok(date) = text.parse()
    {
        (arg, ty) = (Expr::Const(Value::Date(date)), Some(Type::Date));
    }
    let moment = ty.as_ref().is_some_and(Type::is_time);

    let step = match lower.as_str() {
        "add_months" => Some((Step::Months, "add_months(started, 1) is one month later")),
        "workdays" => Some((Step::Workdays, "workdays(due, 3) is three working days later")),
        _ => None,
    };
    if let Some((step, hint)) = step {
        let Some((n, Some(Type::Int))) = second.filter(|_| moment) else { return wrong(hint) };
        let expr = match (&arg, &n) {
            (Expr::Const(date), Expr::Const(n)) => Expr::Const(move_date(step, date, n, zone)?),
            _ => Expr::Move(step, Box::new(arg), Box::new(n)),
        };
        return Ok((expr, ty));
    }

    if lower == "date"
        && let Some((name, _)) = &second
    {
        let (Expr::Const(Value::Str(name)), Some(Type::Timestamp | Type::Appointment)) =
            (name, &ty)
        else {
            return wrong("date(paid, \"Europe/Berlin\") is the day of a timestamp in that zone");
        };
        let func = Func::DateIn(Zone::find(name).map_err(|error| error.at(span.clone()))?);
        let expr = match arg {
            Expr::Const(value) => Expr::Const(call(func, value, zone)),
            arg => Expr::Call(func, Box::new(arg)),
        };
        return Ok((expr, Some(Type::Date)));
    }

    let digits = match second {
        None => 0,
        Some((Expr::Const(Value::Int(n @ 0..=9)), _)) if lower == "round" => n as u32,
        Some(_) if lower == "round" => return wrong("round(x, 2) rounds to 2 digits"),
        Some(_) => return wrong(""),
    };
    let (func, result) = match (lower.as_str(), ty) {
        ("lower", ty) if is_text(ty.as_ref()) => (Func::Lower, Type::String),
        ("upper", ty) if is_text(ty.as_ref()) => (Func::Upper, Type::String),
        ("year", _) if moment => (Func::Year, Type::Int),
        ("quarter", _) if moment => (Func::Quarter, Type::String),
        ("month", _) if moment => (Func::Month, Type::String),
        ("week", _) if moment => (Func::Week, Type::String),
        ("weekday", _) if moment => (Func::Weekday, Type::Int),
        ("date", _) if moment => (Func::Date, Type::Date),
        ("round", Some(ty)) if is_number(&ty) => (Func::Round(digits), ty),
        _ => return wrong(""),
    };
    let expr = match arg {
        Expr::Const(value) => Expr::Const(call(func, value, zone).into_owned()),
        arg => Expr::Call(func, Box::new(arg)),
    };
    Ok((expr, Some(result)))
}

/// Moves a date or the date of a timestamp. Null gives null.
pub(crate) fn move_date(
    step: Step,
    date: &Value<'_>,
    n: &Value<'_>,
    zone: Zone,
) -> Result<Value<'static>, InputError> {
    let Value::Int(n) = *n else { return Ok(Value::Null) };
    let to = |date: Date| match step {
        Step::Days => i64::from(date.0).checked_add(n).and_then(Date::from_days),
        Step::Months => date.add_months(n),
        Step::Workdays => date.add_workdays(n),
    };
    let moved = match *date {
        Value::Date(date) => to(date).map(Value::Date),
        // Zero steps keep the moment, also when its local time occurs two times.
        // The day of the place moves, and the clock on its wall shows the same time.
        Value::Appointment(ref at) => to(at.date()).map(|date| {
            let local = Timestamp(date.midnight().0 + at.local().micros_of_day());
            Value::Appointment(Box::new(Appointment::new(local, at.zone())))
        }),
        Value::Timestamp(at) if n == 0 => Some(Value::Timestamp(at)),
        Value::Timestamp(at) => {
            let local = zone.local(at);
            to(local.date())
                .and_then(|date| zone.moment(Timestamp(date.midnight().0 + local.micros_of_day())))
                .map(Value::Timestamp)
        }
        _ => return Ok(Value::Null),
    };
    moved.ok_or_else(overflow)
}

pub(crate) fn call(func: Func, value: Value<'_>, zone: Zone) -> Value<'_> {
    let date = match &value {
        Value::Date(date) => Some(*date),
        Value::Timestamp(at) => Some(zone.date(*at)),
        Value::Appointment(at) => Some(at.date()),
        _ => None,
    };
    match (func, value) {
        (Func::Lower, Value::Str(s) | Value::Choice(_, s)) => Value::Str(s.to_lowercase().into()),
        (Func::Upper, Value::Str(s) | Value::Choice(_, s)) => Value::Str(s.to_uppercase().into()),
        (Func::Year, _) => date.map_or(Value::Null, |d| Value::Int(d.parts().0.into())),
        (Func::Month, _) => {
            let month = |d: Date| d.parts();
            date.map(month)
                .map_or(Value::Null, |(y, m, _)| Value::Str(format!("{y:04}-{m:02}").into()))
        }
        (Func::Quarter, _) => date.map_or(Value::Null, |d| {
            let (year, month, _) = d.parts();
            Value::Str(format!("{year:04}-Q{}", month.div_ceil(3)).into())
        }),
        (Func::Week, _) => date.map_or(Value::Null, |d| {
            let (year, week) = d.week();
            Value::Str(format!("{year:04}-W{week:02}").into())
        }),
        (Func::Weekday, _) => date.map_or(Value::Null, |d| Value::Int(d.weekday())),
        (Func::Midnight, _) => date.map_or(Value::Null, |d| Value::Timestamp(zone.midnight(d))),
        (Func::Date, _) => date.map_or(Value::Null, Value::Date),
        (Func::DateIn(other), Value::Appointment(at)) => Value::Date(other.date(at.moment())),
        (Func::DateIn(other), Value::Timestamp(at)) => Value::Date(other.date(at)),
        (Func::Round(digits), Value::Decimal(v)) => Value::Decimal(v.round(digits)),
        (Func::Round(digits), Value::Float(v)) => {
            let scale = 10f64.powi(digits as i32);
            let rounded = (v * scale).round() / scale;
            Value::Float(if rounded.is_finite() { rounded } else { v })
        }
        (Func::Round(_), value @ Value::Int(_)) => value,
        _ => Value::Null,
    }
}
