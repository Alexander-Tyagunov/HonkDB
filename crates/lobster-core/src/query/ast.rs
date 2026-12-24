//! The syntax tree of a query, before the type check.

use std::ops::Range;
use std::sync::Arc;

use crate::{Type, Value};

pub(crate) type Span = Range<usize>;

pub(crate) struct Query {
    pub(crate) source: Name,
    /// The earlier time of `orders as of "2026-12-01"`.
    pub(crate) as_of: Option<AsOf>,
    pub(crate) stages: Vec<Stage>,
}

pub(crate) enum AsOf {
    /// Directly after the change with this number.
    Change(u64),
    /// A date, which means the end of that day, or a timestamp.
    Time(Expr),
}

#[derive(Clone)]
pub(crate) struct Name {
    pub(crate) text: String,
    pub(crate) span: Span,
}

pub(crate) enum Stage {
    Where(Expr),
    Select(Vec<Item>),
    Sort(Vec<SortKey>),
    Take(u64),
    Skip(u64),
    /// `group` with the `agg` stage that follows it. Without `group`, the keys are empty.
    Aggregate {
        keys: Vec<Item>,
        items: Vec<Item>,
    },
}

/// An expression with an optional name: `total = price * quantity`.
pub(crate) struct Item {
    pub(crate) name: Option<Name>,
    pub(crate) expr: Expr,
}

pub(crate) struct SortKey {
    pub(crate) expr: Expr,
    pub(crate) descending: bool,
}

pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) span: Span,
    /// The levels of the tree. Each step over the tree calls itself for each level, so the parser
    /// limits them.
    pub(super) height: usize,
}

impl Expr {
    pub(super) fn new(kind: ExprKind, span: Span) -> Self {
        let highest = |all: &[Self]| all.iter().map(|expr| expr.height).max().unwrap_or(0);
        let below = match &kind {
            ExprKind::Literal(_) | ExprKind::Path(_) => 0,
            ExprKind::Not(inner) | ExprKind::Negate(inner) => inner.height,
            ExprKind::Binary(_, left, right) => left.height.max(right.height),
            ExprKind::In(inner, list) => inner.height.max(highest(list)),
            ExprKind::Call(_, args) => highest(args),
        };
        Self { kind, span, height: below + 1 }
    }
}

pub(crate) enum ExprKind {
    Literal(Arc<Literal>),
    /// A field, or a path over links: `customer.country`.
    Path(Vec<Name>),
    Not(Box<Expr>),
    Negate(Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Vec<Expr>),
    Call(Name, Vec<Expr>),
}

/// A value in the text or in a parameter. All uses of a parameter share it.
#[derive(Debug, PartialEq)]
pub(crate) struct Literal {
    pub(crate) value: Value<'static>,
    /// Only when the value does not have all of its type: a currency or a link.
    pub(crate) ty: Option<Type>,
}

impl From<Value<'static>> for Literal {
    fn from(value: Value<'static>) -> Self {
        Self { value, ty: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    Add,
    Sub,
    Mul,
    Div,
}

impl BinaryOp {
    /// Returns the operator for swapped sides: `5 < x` is `x > 5`.
    pub(crate) fn flipped(self) -> Option<Self> {
        Some(match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            _ => return None,
        })
    }
}
