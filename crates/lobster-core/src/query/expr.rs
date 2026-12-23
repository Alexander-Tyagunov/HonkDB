//! Typed expressions and their evaluation.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use lobster_store::{Bytes, Tree};

use super::ast::BinaryOp;
use crate::error::InputError;
use crate::record::{Reader, stored_text_is};
use crate::{Choices, Collection, Decimal, Result, Value, keys};

/// Linked records to keep in memory during one query.
const MAX_LINKS: usize = 1 << 16;
/// The most bytes of linked records to keep in memory.
const MAX_LINK_BYTES: usize = 64 << 20;

/// An expression with resolved columns and checked types.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Const(Value<'static>),
    /// A column, and the links to follow from it.
    Column(usize, Vec<Hop>),
    Not(Box<Expr>),
    Negate(Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Vec<Value<'static>>),
    Call(Func, Box<Expr>),
    /// Another record links to this one. The number is the position in [`Links::reverse`].
    Has(usize),
}

/// One step over a link to a field of the linked record.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hop {
    /// The position in [`Links::trees`].
    pub(crate) tree: usize,
    pub(crate) field: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Func {
    Lower,
    Upper,
    Year,
    Month,
    Date,
    Round(u32),
}

/// A row of a pipeline stage.
pub(crate) trait Row {
    fn column(&self, i: usize) -> Result<Value<'_>>;
    fn to_values(&self) -> Result<Vec<Value<'static>>>;

    /// The stored bytes of a column. The same bytes always mean the same value.
    fn stored(&self, _column: usize) -> Option<&[u8]> {
        None
    }
}

impl Row for Vec<Value<'static>> {
    fn column(&self, i: usize) -> Result<Value<'_>> {
        Ok(self[i].borrow())
    }

    fn to_values(&self) -> Result<Vec<Value<'static>>> {
        Ok(self.clone())
    }
}

/// Records by tree position and id. `None` is a record that does not exist.
type LinkCache = HashMap<(usize, i64), Option<Rc<Bytes>>>;

/// Reads linked records by id and keeps the recent ones.
pub(crate) struct Links<'s> {
    trees: Vec<(&'s Collection, Tree<'s>)>,
    /// The indexes of the links that point to the source collection.
    reverse: Vec<Tree<'s>>,
    cache: RefCell<LinkCache>,
    bytes: Cell<usize>,
}

impl<'s> Links<'s> {
    pub(crate) fn new(trees: Vec<(&'s Collection, Tree<'s>)>, reverse: Vec<Tree<'s>>) -> Self {
        Self { trees, reverse, cache: RefCell::default(), bytes: Cell::new(0) }
    }

    /// Looks in the index of a link for a record that links to `id`.
    fn has(&self, reverse: usize, id: &Value<'_>) -> Result<bool> {
        let mut start = Vec::new();
        keys::encode(id, &mut start);
        let end = keys::successor(start.clone());
        Ok(self.reverse[reverse].has_key_in(&start, end.as_deref())?)
    }

    fn fetch(&self, tree: usize, id: i64) -> Result<Option<Rc<Bytes>>> {
        if let Some(found) = self.cache.borrow().get(&(tree, id)) {
            return Ok(found.clone());
        }
        let found = self.trees[tree].1.get(&keys::record(id as u64))?.map(Rc::new);
        let mut cache = self.cache.borrow_mut();
        let len = found.as_ref().map_or(0, |bytes| bytes.len());
        if cache.len() >= MAX_LINKS || self.bytes.get().saturating_add(len) > MAX_LINK_BYTES {
            cache.clear();
            self.bytes.set(0);
        }
        self.bytes.set(self.bytes.get().saturating_add(len));
        cache.insert((tree, id), found.clone());
        Ok(found)
    }
}

impl Expr {
    pub(crate) fn eval<'r>(&'r self, row: &'r impl Row, links: &Links<'_>) -> Result<Value<'r>> {
        Ok(match self {
            Self::Const(value) => value.borrow(),
            Self::Column(i, hops) => {
                let mut value = row.column(*i)?;
                for hop in hops {
                    let Value::Int(id) = value else { return Ok(Value::Null) };
                    let Some(bytes) = links.fetch(hop.tree, id)? else { return Ok(Value::Null) };
                    let ty = &links.trees[hop.tree].0.fields[hop.field].ty;
                    value =
                        Choices::decode(Reader::new(&bytes, 0).nth(hop.field)?, ty)?.into_owned();
                }
                value
            }
            Self::Not(inner) => Value::Bool(!inner.is_true(row, links)?),
            Self::Negate(inner) => negate(&inner.eval(row, links)?)?,
            Self::Binary(BinaryOp::And, l, r) => {
                Value::Bool(l.is_true(row, links)? && r.is_true(row, links)?)
            }
            Self::Binary(BinaryOp::Or, l, r) => {
                Value::Bool(l.is_true(row, links)? || r.is_true(row, links)?)
            }
            Self::Binary(op, l, r) => binary(*op, &l.eval(row, links)?, &r.eval(row, links)?)?,
            Self::In(inner, list) => {
                let value = inner.eval(row, links)?;
                Value::Bool(list.iter().any(|item| equal(&value, item)))
            }
            Self::Call(func, inner) => call(*func, inner.eval(row, links)?),
            Self::Has(reverse) => Value::Bool(links.has(*reverse, &row.column(0)?)?),
        })
    }

    /// Evaluates a condition. Null counts as false.
    pub(crate) fn is_true(&self, row: &impl Row, links: &Links<'_>) -> Result<bool> {
        // The most usual filter, `status = "paid"`, needs no copy and no check of the text.
        if let Self::Binary(op @ (BinaryOp::Eq | BinaryOp::Ne), l, r) = self
            && let (Self::Column(column, hops), Self::Const(Value::Str(text))) = (&**l, &**r)
            && hops.is_empty()
            && let Some(is_equal) =
                row.stored(*column).and_then(|bytes| stored_text_is(bytes, text))
        {
            return Ok(is_equal == (*op == BinaryOp::Eq));
        }
        match self {
            Self::Binary(BinaryOp::And, l, r) => {
                Ok(l.is_true(row, links)? && r.is_true(row, links)?)
            }
            Self::Binary(BinaryOp::Or, l, r) => {
                Ok(l.is_true(row, links)? || r.is_true(row, links)?)
            }
            _ => Ok(self.eval(row, links)? == Value::Bool(true)),
        }
    }

    /// Calls `visit` for each column that the expression reads.
    pub(crate) fn columns(&self, visit: &mut impl FnMut(usize)) {
        match self {
            Self::Const(_) => {}
            Self::Column(i, _) => visit(*i),
            Self::Has(_) => visit(0),
            Self::Not(e) | Self::Negate(e) | Self::In(e, _) | Self::Call(_, e) => e.columns(visit),
            Self::Binary(_, l, r) => {
                l.columns(visit);
                r.columns(visit);
            }
        }
    }
}

/// Null is equal to null and to nothing else.
fn equal(a: &Value<'_>, b: &Value<'_>) -> bool {
    a.is_null() == b.is_null() && a.compare(b) == Ordering::Equal
}

pub(crate) fn binary(op: BinaryOp, a: &Value<'_>, b: &Value<'_>) -> Result<Value<'static>> {
    let ordered = |test: fn(Ordering) -> bool| {
        Value::Bool(!a.is_null() && !b.is_null() && test(a.compare(b)))
    };
    let text = |test: fn(&str, &str) -> bool| match (a, b) {
        (Value::Str(a) | Value::Choice(_, a), Value::Str(b) | Value::Choice(_, b)) => {
            Value::Bool(test(a, b))
        }
        _ => Value::Bool(false),
    };
    Ok(match op {
        BinaryOp::Eq => Value::Bool(equal(a, b)),
        BinaryOp::Ne => Value::Bool(!equal(a, b)),
        BinaryOp::Lt => ordered(Ordering::is_lt),
        BinaryOp::Le => ordered(Ordering::is_le),
        BinaryOp::Gt => ordered(Ordering::is_gt),
        BinaryOp::Ge => ordered(Ordering::is_ge),
        BinaryOp::Contains => text(|a, b| a.contains(b)),
        BinaryOp::StartsWith => text(|a, b| a.starts_with(b)),
        BinaryOp::And => Value::Bool(*a == Value::Bool(true) && *b == Value::Bool(true)),
        BinaryOp::Or => Value::Bool(*a == Value::Bool(true) || *b == Value::Bool(true)),
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => arithmetic(op, a, b)?,
    })
}

/// Null gives null. A division by zero gives null too.
fn arithmetic(op: BinaryOp, a: &Value<'_>, b: &Value<'_>) -> Result<Value<'static>> {
    use BinaryOp::{Add, Div, Mul, Sub};
    let result = match (a, b) {
        (Value::Null, _) | (_, Value::Null) => return Ok(Value::Null),
        (Value::Int(a), Value::Int(b)) if op != Div => match op {
            Add => a.checked_add(*b),
            Sub => a.checked_sub(*b),
            _ => a.checked_mul(*b),
        }
        .map(Value::Int),
        (Value::Date(a), Value::Date(b)) => Some(Value::Int(i64::from(a.0) - i64::from(b.0))),
        (Value::Date(a), Value::Int(days)) => signed(op, *days)
            .and_then(|days| i64::from(a.0).checked_add(days))
            .and_then(crate::Date::from_days)
            .map(Value::Date),
        (Value::Timestamp(a), Value::Int(days)) => {
            signed(op, *days).and_then(|days| a.checked_add_days(days)).map(Value::Timestamp)
        }
        _ => match (as_decimal(a), as_decimal(b)) {
            (Some(_), Some(Decimal(0))) if op == Div => return Ok(Value::Null),
            (Some(a), Some(b)) => match op {
                Add => a.checked_add(b),
                Sub => a.checked_sub(b),
                Mul => a.checked_mul(b),
                _ => a.checked_div(b),
            }
            .map(Value::Decimal),
            _ => {
                let (a, b) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
                let result = match op {
                    Add => a + b,
                    Sub => a - b,
                    Mul => a * b,
                    _ => a / b,
                };
                Some(if result.is_finite() { Value::Float(result) } else { Value::Null })
            }
        },
    };
    result.ok_or_else(overflow)
}

fn signed(op: BinaryOp, days: i64) -> Option<i64> {
    if op == BinaryOp::Sub { days.checked_neg() } else { Some(days) }
}

fn negate(value: &Value<'_>) -> Result<Value<'static>> {
    match value {
        Value::Float(v) => Ok(Value::Float(-v)),
        other => arithmetic(BinaryOp::Sub, &Value::Int(0), other),
    }
}

fn as_decimal(value: &Value<'_>) -> Option<Decimal> {
    match value {
        Value::Int(v) => Some(Decimal::from(*v)),
        Value::Decimal(v) => Some(*v),
        _ => None,
    }
}

pub(crate) fn overflow() -> crate::Error {
    InputError::new("the result of a calculation is too large").into()
}

pub(crate) fn call(func: Func, value: Value<'_>) -> Value<'_> {
    let date = match &value {
        Value::Date(date) => Some(*date),
        Value::Timestamp(at) => Some(at.date()),
        _ => None,
    };
    match (func, value) {
        (Func::Lower, Value::Str(s) | Value::Choice(_, s)) => Value::Str(s.to_lowercase().into()),
        (Func::Upper, Value::Str(s) | Value::Choice(_, s)) => Value::Str(s.to_uppercase().into()),
        (Func::Year, _) => date.map_or(Value::Null, |d| Value::Int(d.parts().0.into())),
        (Func::Month, _) => {
            let month = |d: crate::Date| d.parts();
            date.map(month)
                .map_or(Value::Null, |(y, m, _)| Value::Str(format!("{y:04}-{m:02}").into()))
        }
        (Func::Date, _) => date.map_or(Value::Null, Value::Date),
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
