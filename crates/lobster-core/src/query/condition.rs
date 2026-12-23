//! A condition on one record, without a query around it.

use super::expr::{Expr, Links, Row};
use super::{bind, parser};
use crate::error::InputError;
use crate::{Catalog, Collection, Result, Value};

/// A condition with checked types.
#[derive(Debug)]
pub(crate) struct Condition(Expr);

impl Condition {
    pub(crate) fn new(
        catalog: &Catalog,
        collection: &Collection,
        text: &str,
    ) -> std::result::Result<Self, InputError> {
        bind::condition(catalog, collection, &parser::condition(text)?).map(Self)
    }

    pub(crate) fn is_true(&self, id: u64, values: &[Value<'_>]) -> Result<bool> {
        let links = Links::new(Vec::new(), Vec::new());
        self.0.is_true(&NewRecord { id, values }, &links)
    }
}

/// A record that is not in the file yet.
struct NewRecord<'r> {
    id: u64,
    values: &'r [Value<'r>],
}

impl Row for NewRecord<'_> {
    fn column(&self, i: usize) -> Result<Value<'_>> {
        Ok(match i.checked_sub(1) {
            None => Value::Int(self.id as i64),
            Some(field) => self.values[field].borrow(),
        })
    }

    fn to_values(&self) -> Result<Vec<Value<'static>>> {
        (0..=self.values.len()).map(|i| Ok(self.column(i)?.into_owned())).collect()
    }
}
