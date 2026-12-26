//! Expressions over the rows of a file that is not in the database yet.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::bind::{Binder, Column, Result};
use super::expr::{Expr, Links, Row};
use super::formula::no_links;
use super::parser;
use crate::{Catalog, Collection, Type, Value, Zone};

/// An expression of LobsterQuery over any row of values, for example `price * quantity`.
#[derive(Debug)]
pub struct RowFormula {
    expr: Expr,
    ty: Option<Type>,
    zone: Zone,
}

impl RowFormula {
    /// Reads an expression. `columns` are the names and types of the values in each row.
    pub fn new(columns: &[Column], text: &str, zone: Zone) -> Result<Self> {
        let parsed = parser::formula(text)?;
        Self::bind(columns, zone, |binder| binder.expr(&parsed))
    }

    /// Reads a condition, as after `where`.
    pub fn condition(columns: &[Column], text: &str, zone: Zone) -> Result<Self> {
        let parsed = parser::formula(text)?;
        Self::bind(columns, zone, |binder| Ok((binder.condition(&parsed)?, Some(Type::Bool))))
    }

    fn bind(
        columns: &[Column],
        zone: Zone,
        bind: impl FnOnce(&mut Binder<'_>) -> Result<(Expr, Option<Type>)>,
    ) -> Result<Self> {
        let (catalog, none) = (Catalog::default(), Collection::empty());
        let mut binder = Binder::new(&catalog, &none, zone);
        // A row of a file is not a record, so it has no links and no computed fields.
        binder.source = None;
        binder.scope = columns.to_vec();
        let (expr, ty) = bind(&mut binder)?;
        Ok(Self { expr, ty, zone })
    }

    /// The type of the result, or `None` for a formula that is always null.
    pub fn ty(&self) -> Option<&Type> {
        self.ty.as_ref()
    }

    /// Prepares the calculation for many rows. Its patterns stop with an error when somebody sets
    /// `stop`.
    pub fn runner(&self, stop: Option<Arc<AtomicBool>>) -> RowRunner<'_> {
        let mut links = no_links(self.zone);
        links.budget.get_mut().cancel = stop;
        RowRunner { formula: self, links }
    }
}

/// Calculates a [`RowFormula`] for one row after the other.
pub struct RowRunner<'f> {
    formula: &'f RowFormula,
    links: Links<'static>,
}

impl RowRunner<'_> {
    /// The result for a row, which has one value for each column.
    pub fn value(&self, row: &[Value<'_>]) -> crate::Result<Value<'static>> {
        Ok(self.formula.expr.eval(&Values(row), &self.links)?.into_owned())
    }

    /// Returns `true` when the condition holds for a row.
    pub fn is_true(&self, row: &[Value<'_>]) -> crate::Result<bool> {
        self.formula.expr.is_true(&Values(row), &self.links)
    }
}

struct Values<'r>(&'r [Value<'r>]);

impl Row for Values<'_> {
    fn column(&self, i: usize) -> crate::Result<Value<'_>> {
        Ok(self.0[i].borrow())
    }

    fn to_values(&self) -> crate::Result<Vec<Value<'static>>> {
        Ok(self.0.iter().map(|value| value.clone().into_owned()).collect())
    }
}
