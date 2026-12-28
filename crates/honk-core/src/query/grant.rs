//! The rule of a role: `read customers, orders; write orders where owner = me()`.

use super::ast::{Expr, Name};
use super::bind::Result;
use super::names::{is_same_expr, is_same_option};
use super::parser::{Parser, whole};

const EXAMPLE: &str = "for example: read customers, orders; write orders where owner = me()";

/// One part of a rule: what the role can do with some collections.
pub(crate) struct Grant {
    pub(crate) names: Vec<Name>,
    pub(crate) can_write: bool,
    /// Only the records that match. It is for each of the collections.
    pub(crate) condition: Option<Expr>,
}

impl Grant {
    /// Compares all but the names, see `query/names.rs`.
    pub(super) fn has_same_parts(&self, other: &Self) -> bool {
        let Self { names, can_write, condition } = self;
        names.len() == other.names.len()
            && *can_write == other.can_write
            && is_same_option(condition.as_ref(), other.condition.as_ref(), is_same_expr)
    }
}

pub(crate) fn grants(text: &str) -> Result<Vec<Grant>> {
    whole(text, Parser::grants, "the end of the rule")
}

impl Parser {
    fn grants(&mut self) -> Result<Vec<Grant>> {
        let mut grants = vec![self.grant()?];
        while self.eat(";") && !self.is_end() {
            grants.push(self.grant()?);
        }
        Ok(grants)
    }

    fn grant(&mut self) -> Result<Grant> {
        let can_write = self.eat_word("write");
        if !can_write && !self.eat_word("read") {
            return Err(self.unexpected("'read' or 'write'").hint(EXAMPLE));
        }
        let names = self.list(Self::name)?;
        let condition = if self.eat_word("where") { Some(self.expr()?) } else { None };
        if condition.is_some() && self.eat(",") {
            // It would not be clear which collections have the condition.
            return Err(self
                .unexpected("';' after a condition")
                .hint("start a new part: read customers where active; read products"));
        }
        Ok(Grant { names, can_write, condition })
    }
}
