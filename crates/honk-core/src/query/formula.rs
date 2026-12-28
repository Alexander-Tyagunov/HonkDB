//! Expressions in the schema: checks and computed fields. They use only one record.

use super::ast::{self, BinaryOp, Name};
use super::bind::{Binder, Column, Patterns, Result, Stage, Typed};
use super::budget::Deadline;
use super::expr::{Expr, Links, Row};
use super::names::{Place, Use};
use super::parser;
use crate::error::InputError;
use crate::{Catalog, Collection, Computed, Field, Type, Value, Zone};

/// The most bytes of computed fields that one query can use. Each use of a name counts.
const MAX_EXPANDED: usize = 200_000;

/// An expression of the schema with checked types.
#[derive(Clone, Debug)]
pub(crate) struct Formula(Expr, Zone);

impl Formula {
    /// A condition that gives the same result each day.
    pub(crate) fn condition(catalog: &Catalog, source: &Collection, text: &str) -> Result<Self> {
        let expr = parser::formula(text)?;
        let zone = catalog.zone()?;
        let mut binder = Binder::new(catalog, source, zone);
        let bound = binder.condition(&expr)?;
        own_record(&binder)?;
        if binder.uses_clock {
            return Err(InputError::new("a condition cannot use today() or now()")
                .hint("a correct record would become wrong without a change"));
        }
        Ok(Self(bound, zone))
    }

    /// The condition of a role for the client `user`.
    pub(crate) fn of_role(
        catalog: &Catalog,
        source: &Collection,
        condition: &ast::Expr,
        user: &str,
    ) -> Result<Self> {
        let zone = catalog.zone()?;
        let mut binder = Binder::new(catalog, source, zone);
        binder.user = Some(user.to_owned());
        let bound = binder.condition(condition)?;
        own_record(&binder)?;
        let bound = if bound.can_fail() { Expr::OrHidden(Box::new(bound)) } else { bound };
        Ok(Self(bound, zone))
    }

    /// One of the two conditions. Both have the zone of the database.
    pub(crate) fn or(self, other: &Self) -> Self {
        let other = Box::new(other.0.clone());
        Self(Expr::Binary(BinaryOp::Or, Box::new(self.0), other), self.1)
    }

    /// The condition for a query in another time zone, which must not change its result.
    pub(super) fn filter(&self, zone: Zone) -> Expr {
        let condition = self.0.clone();
        if zone == self.1 { condition } else { Expr::InZone(Box::new(condition), self.1) }
    }

    /// The most bytes that its patterns use.
    pub(super) fn pattern_memory(&self) -> usize {
        self.0.pattern_memory()
    }

    /// The value of a computed field, and its type.
    pub(crate) fn computed(
        catalog: &Catalog,
        source: &Collection,
        field: &Computed,
    ) -> Result<(Self, Type)> {
        let zone = catalog.zone()?;
        let (expr, ty, ..) = bind_computed(catalog, source, field, zone, Patterns::Build)?;
        Ok((Self(expr, zone), ty))
    }

    /// The default of field `f`. It uses the clock and the fields that a person writes.
    pub(crate) fn default(
        catalog: &Catalog,
        source: &Collection,
        f: usize,
        text: &str,
    ) -> Result<Self> {
        let zone = catalog.zone()?;
        let mut binder = Binder::new(catalog, source, zone);
        binder.is_computed = true;
        let (expr, ty) = binder.expr(&parser::formula(text)?)?;
        own_record(&binder)?;
        let mut wrong = None;
        expr.columns(&mut |i| {
            // Column 0 is the id, which a new record does not have yet.
            let field = i.checked_sub(1).map(|i| &source.fields[i]);
            if field.is_none_or(|f| f.default_expression.is_some() || f.auto.is_some()) {
                wrong = Some(field.map_or(crate::ID, |field| field.name.as_str()));
            }
        });
        if let Some(name) = wrong {
            return Err(InputError::new(format!("it cannot use '{name}'"))
                .hint("use only fields that are not calculated"));
        }
        let to = &source.fields[f].ty;
        match ty {
            Some(ty) if can_become(&ty, to) => Ok(Self(expr, zone)),
            Some(ty) => Err(InputError::new(format!("it is a {ty}, and the field is a {to}"))),
            None => Err(InputError::new("null is not a default")),
        }
    }

    /// Returns `true` when it uses the id or an automatic number of its record.
    pub(crate) fn uses_a_count(&self, collection: &Collection) -> bool {
        let mut found = false;
        self.0.columns(&mut |i| {
            // Column 0 is the id.
            let field = i.checked_sub(1).and_then(|i| collection.fields.get(i));
            found |= field.is_none_or(|field| field.auto.is_some());
        });
        found
    }

    /// Only patterns look at `end`: other work is short.
    pub(crate) fn is_true(
        &self,
        id: u64,
        values: &[Value<'_>],
        end: Deadline,
    ) -> crate::Result<bool> {
        self.0.is_true(&NewRecord { id, values }, &no_links_until(self.1, end))
    }

    pub(crate) fn value(
        &self,
        id: u64,
        values: &[Value<'_>],
        end: Deadline,
    ) -> crate::Result<Value<'static>> {
        Ok(self.0.eval(&NewRecord { id, values }, &no_links_until(self.1, end))?.into_owned())
    }
}

/// Makes sure that a field can get the value of an expression.
pub(super) fn assignable(
    expr: &Expr,
    from: Option<&Type>,
    field: &Field,
    zone: Zone,
) -> Result<()> {
    let Some(from) = from else { return Ok(()) };
    if let Expr::Const(Value::Str(text)) = expr {
        // An empty text is null for most types, which `null` says better.
        return Value::from_text(text, &field.ty, zone).map(drop);
    }
    let is_text = matches!((from, &field.ty), (Type::Choice(_), Type::String));
    let is_id =
        matches!((from, &field.ty), (Type::Int, Type::Link(_)) | (Type::Link(_), Type::Int));
    if is_text || is_id || can_become(from, &field.ty) {
        return Ok(());
    }
    Err(InputError::new(format!("'{}' is a {}, and the value is a {from}", field.name, field.ty)))
}

/// Returns `true` when a field of type `to` can store each value of `from`, or gives an error for
/// a number that does not fit.
fn can_become(from: &Type, to: &Type) -> bool {
    from == to
        || matches!(
            (from, to),
            (Type::Int, Type::Float | Type::Decimal | Type::Money(_))
                | (Type::Decimal, Type::Float | Type::Money(_))
                | (Type::Money(_), Type::Decimal)
        )
}

pub(super) fn no_links(zone: Zone) -> Links<'static> {
    Links::new(Vec::new(), Vec::new(), zone)
}

pub(super) fn no_links_until(zone: Zone, end: Deadline) -> Links<'static> {
    let mut links = no_links(zone);
    links.budget.get_mut().deadline = end;
    links
}

pub(super) fn own_record(binder: &Binder<'_>) -> Result<()> {
    if binder.linked.is_empty() && binder.reverse.is_empty() {
        return Ok(());
    }
    Err(InputError::new("this text cannot use another record")
        .hint("use only the fields of the record itself"))
}

/// The names in an expression of the schema. `user` is only for the condition of a role.
pub(super) fn uses(
    catalog: &Catalog,
    source: &Collection,
    expr: &ast::Expr,
    is_computed: bool,
    user: Option<String>,
) -> Result<Vec<Use>> {
    let mut binder = Binder::new(catalog, source, catalog.zone()?);
    (binder.is_computed, binder.user) = (is_computed, user);
    binder.for_patterns = Patterns::Skip;
    binder.expr(expr)?;
    own_record(&binder)?;
    Ok(binder.uses)
}

/// Gives the expression, its type, `true` when it uses the clock, and the number of its patterns.
fn bind_computed(
    catalog: &Catalog,
    source: &Collection,
    field: &Computed,
    zone: Zone,
    patterns: Patterns,
) -> Result<(Expr, Type, bool, usize)> {
    let bind = || {
        let expr = parser::formula(&field.expression)?;
        let mut binder = Binder::new(catalog, source, zone);
        (binder.is_computed, binder.for_patterns) = (true, patterns);
        let (bound, ty) = binder.expr(&expr)?;
        own_record(&binder)?;
        match ty {
            None => Err(InputError::new("null has no type")),
            Some(Type::Link(_)) => Err(InputError::new("a computed field cannot be a link")),
            Some(ty) => Ok((bound, ty, binder.uses_clock, binder.patterns)),
        }
    };
    bind().map_err(|error| error.in_rule(format!("the computed field '{}'", field.name)))
}

impl<'c> Binder<'c> {
    /// Resolves a name that is not a column: a computed field stands for its expression. Thus the
    /// planner can use the indexes of the fields in it.
    pub(super) fn computed(&mut self, path: &[Name]) -> Result<Typed> {
        let name = &path[0];
        // After `select` or `agg`, a row is no longer a record.
        let fields = self.source.map_or(&[][..], |source| source.computed.as_slice());
        let Some(place) = fields.iter().position(|field| field.name == name.text) else {
            let known = self.scope.iter().map(|c| c.name.as_str());
            let known = known.chain(fields.iter().map(|field| field.name.as_str()));
            return Err(InputError::unknown("field", &name.text, known).at(name.span.clone()));
        };
        let field = &fields[place];
        if let Some(source) = self.source {
            self.note(name, Place::Computed(source.number, place));
        }
        if self.is_computed {
            return Err(InputError::new(format!("'{}' is a computed field too", field.name))
                .hint("use its expression in place of its name"));
        }
        let (expr, ty) = self.expand(field).map_err(|error| error.at(name.span.clone()))?;
        if let Some(next) = path.get(1) {
            return Err(InputError::new(format!("'{}' is a {ty}, not a link", field.name))
                .hint("only a link can have a dot after it")
                .at(next.span.clone()));
        }
        Ok((expr, Some(ty)))
    }

    fn expand(&mut self, field: &Computed) -> Result<(Expr, Type)> {
        let source = self.source.ok_or_else(|| InputError::new("there is no record here"))?;
        self.expanded = self.expanded.saturating_add(field.expression.len());
        if self.expanded > MAX_EXPANDED {
            return Err(InputError::new("the query uses computed fields too many times"));
        }
        let (expr, ty, uses_clock, patterns) =
            bind_computed(self.catalog, source, field, self.zone, self.for_patterns)?;
        self.count_patterns(patterns)?;
        self.uses_clock |= uses_clock;
        Ok((expr, ty))
    }

    /// Adds the computed fields to a result of complete records.
    pub(super) fn add_computed(&mut self, stages: &mut Vec<Stage>) -> Result<()> {
        let fields = self.source.map_or(&[][..], |source| source.computed.as_slice());
        if fields.is_empty() {
            return Ok(());
        }
        let mut all: Vec<Expr> =
            (0..self.scope.len()).map(|i| Expr::Column(i, Vec::new())).collect();
        for field in fields {
            let (expr, ty) = self.expand(field)?;
            all.push(expr);
            self.scope.push(Column { name: field.name.clone(), ty });
        }
        stages.push(Stage::Project(all));
        Ok(())
    }
}

/// A record that is not in the file yet.
pub(super) struct NewRecord<'r> {
    pub(super) id: u64,
    pub(super) values: &'r [Value<'r>],
}

impl Row for NewRecord<'_> {
    fn column(&self, i: usize) -> crate::Result<Value<'_>> {
        Ok(match i.checked_sub(1) {
            None => Value::Int(self.id as i64),
            Some(field) => self.values[field].borrow(),
        })
    }

    fn to_values(&self) -> crate::Result<Vec<Value<'static>>> {
        (0..=self.values.len()).map(|i| Ok(self.column(i)?.into_owned())).collect()
    }
}
