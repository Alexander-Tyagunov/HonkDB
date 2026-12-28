//! The type checker. It resolves names, checks types and folds constants.

use super::action::Event;
use super::ast::{self, BinaryOp, ExprKind, Literal, Name, Span};
use super::expr::{Expr, Hop};
use super::functions::{self, Step, move_date};
use super::names::{Place, Use};
use super::parser::no_pattern;
use super::past::{self, Moment};
use super::source::{self, Source};
use super::types::{fold, is_number, is_text, type_of, unify};
use crate::error::{InputError, cut};
use crate::{Catalog, Collection, Field, ID, Timestamp, Type, Value, Zone};

/// The most patterns of a query or of an expression in the schema.
const MAX_PATTERNS: usize = 20;

pub(super) type Result<T> = std::result::Result<T, InputError>;

/// A column of a result, with its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    /// The name, for example `customer.country` or `sum_total`.
    pub name: String,
    /// The type.
    pub ty: Type,
}

/// A checked query.
pub(crate) struct Bound<'c> {
    pub(crate) source: &'c Collection,
    /// The collections that the query reaches over links.
    pub(crate) linked: Vec<&'c Collection>,
    /// The links to the source collection that `has()` uses: a collection and its field.
    pub(crate) reverse: Vec<(&'c Collection, usize)>,
    /// The earlier time that the query is about.
    pub(crate) moment: Option<Moment>,
    pub(crate) stages: Vec<Stage>,
    pub(crate) columns: Vec<Column>,
    /// The records that the rows show.
    pub(crate) shows: Option<Source>,
}

pub(crate) enum Stage {
    Filter(Expr),
    Project(Vec<Expr>),
    /// Expressions, each with `true` for descending order.
    Sort(Vec<(Expr, bool)>),
    Take(u64),
    Skip(u64),
    Aggregate {
        keys: Vec<Expr>,
        aggs: Vec<Agg>,
    },
}

pub(crate) struct Agg {
    pub(crate) func: AggFunc,
    /// The argument. `count()` has none.
    pub(crate) arg: Option<Expr>,
}

impl Bound<'_> {
    /// The most bytes that the patterns in the stages use.
    pub(super) fn pattern_memory(&self) -> usize {
        let of = |stage: &Stage| -> usize {
            match stage {
                Stage::Filter(expr) => expr.pattern_memory(),
                Stage::Project(all) => all.iter().map(Expr::pattern_memory).sum(),
                Stage::Sort(keys) => keys.iter().map(|(expr, _)| expr.pattern_memory()).sum(),
                Stage::Take(_) | Stage::Skip(_) => 0,
                Stage::Aggregate { keys, aggs } => {
                    let args = aggs.iter().filter_map(|agg| agg.arg.as_ref());
                    keys.iter().chain(args).map(Expr::pattern_memory).sum()
                }
            }
        };
        self.stages.iter().map(of).sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggFunc {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

const AGGREGATES: [(&str, AggFunc); 5] = [
    ("count", AggFunc::Count),
    ("sum", AggFunc::Sum),
    ("avg", AggFunc::Avg),
    ("min", AggFunc::Min),
    ("max", AggFunc::Max),
];

pub(crate) fn bind<'c>(catalog: &'c Catalog, query: &ast::Query, zone: Zone) -> Result<Bound<'c>> {
    let source =
        catalog.collection(&query.source.text).map_err(|e| e.at(query.source.span.clone()))?;
    let moment =
        query.as_of.as_ref().map(|as_of| past::moment(catalog, source, as_of, zone)).transpose()?;
    let mut binder = Binder::new(catalog, source, zone);
    let mut stages = query.stages.iter().map(|s| binder.stage(s)).collect::<Result<_>>()?;
    binder.add_computed(&mut stages)?;
    binder.leave_out_vector(&mut stages);
    let Binder { linked, reverse, scope: columns, .. } = binder;
    let shows = source::of(query, source, &columns);
    Ok(Bound { source, linked, reverse, moment, stages, columns, shows })
}

/// What the type check does with a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Patterns {
    Build,
    /// Only for the names in a rule. The expressions do not work, and each pattern is a part of the
    /// syntax tree. To build it needs much time, and a rename reads all rules.
    Skip,
}

/// An expression and its type. The type of the literal `null` is `None`.
pub(super) type Typed = (Expr, Option<Type>);

pub(super) struct Binder<'c> {
    pub(super) catalog: &'c Catalog,
    pub(super) zone: Zone,
    /// The source collection. After `select` or `agg`, a row is no longer a record.
    pub(super) source: Option<&'c Collection>,
    pub(super) linked: Vec<&'c Collection>,
    pub(super) reverse: Vec<(&'c Collection, usize)>,
    /// The columns that the current stage can use.
    pub(super) scope: Vec<Column>,
    /// The query uses `today()` or `now()`.
    pub(super) uses_clock: bool,
    /// The expression is a computed field, which cannot use another one.
    pub(super) is_computed: bool,
    /// The result of `me()`, which works only in the rule of a role.
    pub(super) user: Option<String>,
    /// The record that started an action. `new.total` and `old.total` are its values.
    pub(super) event: Option<Event<'c>>,
    /// The bytes of the computed fields that the query used until now.
    pub(super) expanded: usize,
    /// The number of patterns until now, also in computed fields.
    pub(super) patterns: usize,
    pub(super) for_patterns: Patterns,
    /// The names of collections and of fields of records, in the order of their check.
    pub(super) uses: Vec<Use>,
}

impl<'c> Binder<'c> {
    pub(super) fn new(catalog: &'c Catalog, source: &'c Collection, zone: Zone) -> Self {
        let id = Column { name: ID.to_owned(), ty: Type::Int };
        let column = |f: &Field| Column { name: f.name.clone(), ty: f.ty.clone() };
        let scope = std::iter::once(id).chain(source.fields.iter().map(column)).collect();
        Self {
            catalog,
            zone,
            source: Some(source),
            linked: Vec::new(),
            reverse: Vec::new(),
            scope,
            uses_clock: false,
            is_computed: false,
            user: None,
            event: None,
            expanded: 0,
            patterns: 0,
            for_patterns: Patterns::Build,
            uses: Vec::new(),
        }
    }

    pub(super) fn note(&mut self, name: &Name, place: Place) {
        self.uses.push(Use { span: name.span.clone(), place });
    }

    /// The names in an action. Without a `target`, a name is a field of the event.
    pub(super) fn for_action(
        catalog: &'c Catalog,
        target: Option<&'c Collection>,
        event: Option<Event<'c>>,
        zone: Zone,
    ) -> Self {
        match target {
            Some(target) => Self { event, ..Self::new(catalog, target, zone) },
            None => Self {
                catalog,
                zone,
                source: None,
                linked: Vec::new(),
                reverse: Vec::new(),
                scope: Vec::new(),
                uses_clock: false,
                is_computed: false,
                user: None,
                event,
                expanded: 0,
                patterns: 0,
                for_patterns: Patterns::Build,
                uses: Vec::new(),
            },
        }
    }

    /// A complete note is without the 384 characters of its vector, which tell a reader nothing. `select
    /// vector` shows it.
    fn leave_out_vector(&mut self, stages: &mut Vec<Stage>) {
        let is_vector = |column: &Column| column.name == "vector";
        if self.source.is_some_and(|source| source.memory)
            && let Some(vector) = self.scope.iter().position(is_vector)
        {
            self.scope.remove(vector);
            let others = (0..=self.scope.len()).filter(|i| *i != vector);
            stages.push(Stage::Project(others.map(|i| Expr::Column(i, Vec::new())).collect()));
        }
    }

    fn stage(&mut self, stage: &ast::Stage) -> Result<Stage> {
        Ok(match stage {
            ast::Stage::Where(expr) => Stage::Filter(self.condition(expr)?),
            ast::Stage::Take(n) => Stage::Take(*n),
            ast::Stage::Skip(n) => Stage::Skip(*n),
            ast::Stage::Sort(keys) => Stage::Sort(
                keys.iter()
                    .map(|key| {
                        let (expr, ty) = self.expr(&key.expr)?;
                        has_order(ty.as_ref(), "sort by", &key.expr.span)?;
                        Ok((expr, key.descending))
                    })
                    .collect::<Result<_>>()?,
            ),
            ast::Stage::Select(items) => {
                let (exprs, columns) = self.items(items)?;
                self.scope = columns;
                self.source = None;
                Stage::Project(exprs)
            }
            ast::Stage::Aggregate { keys, items } => {
                let (key_exprs, mut columns) = self.items(keys)?;
                for (key, column) in keys.iter().zip(&columns) {
                    has_order(Some(&column.ty), "group by", &key.expr.span)?;
                }
                let mut aggs = Vec::with_capacity(items.len());
                for item in items {
                    let (agg, column) = self.aggregate(item)?;
                    add_column(&mut columns, column, &item.expr.span)?;
                    aggs.push(agg);
                }
                self.scope = columns;
                self.source = None;
                Stage::Aggregate { keys: key_exprs, aggs }
            }
        })
    }

    fn items(&mut self, items: &[ast::Item]) -> Result<(Vec<Expr>, Vec<Column>)> {
        let mut exprs = Vec::with_capacity(items.len());
        let mut columns = Vec::with_capacity(items.len());
        for item in items {
            let (expr, ty) = self.expr(&item.expr)?;
            let name = match (&item.name, &item.expr.kind) {
                (Some(name), _) => name.text.clone(),
                (None, ExprKind::Path(path)) => dotted(path),
                _ => return Err(needs_name(&item.expr.span)),
            };
            let ty = ty.unwrap_or(Type::String);
            add_column(&mut columns, Column { name, ty }, &item.expr.span)?;
            exprs.push(expr);
        }
        Ok((exprs, columns))
    }

    fn aggregate(&mut self, item: &ast::Item) -> Result<(Agg, Column)> {
        let span = &item.expr.span;
        let hint = "use count(), sum(x), avg(x), min(x) or max(x)";
        let ExprKind::Call(name, args) = &item.expr.kind else {
            return Err(InputError::new("agg needs an aggregate function")
                .hint(hint)
                .at(span.clone()));
        };
        let Some((label, func)) = find_aggregate(&name.text) else {
            let known = AGGREGATES.iter().map(|(name, _)| *name);
            return Err(
                InputError::unknown("aggregate function", &name.text, known).at(span.clone())
            );
        };
        let arg = match (args.as_slice(), func) {
            ([], AggFunc::Count) => None,
            ([arg], _) => Some(arg),
            _ => {
                return Err(InputError::new(format!("{label} needs one argument")).at(span.clone()));
            }
        };
        let typed = arg.map(|arg| self.expr(arg)).transpose()?;
        let (expr, ty) = typed.map_or((None, None), |(expr, ty)| (Some(expr), ty));
        let ty = match (func, ty) {
            (AggFunc::Count, _) => Type::Int,
            (
                AggFunc::Sum,
                Some(ty @ (Type::Int | Type::Decimal | Type::Float | Type::Money(_))),
            ) => ty,
            (AggFunc::Avg, Some(Type::Float)) => Type::Float,
            (AggFunc::Avg, Some(Type::Int | Type::Decimal | Type::Money(_))) => Type::Decimal,
            (AggFunc::Min | AggFunc::Max, Some(ty)) if ty.has_order() => ty,
            (_, ty) => {
                let ty = ty.map_or("null".to_owned(), |ty| ty.to_string());
                return Err(InputError::new(format!("{label} cannot use a {ty}")).at(span.clone()));
            }
        };
        let name = match (&item.name, arg.map(|arg| &arg.kind)) {
            (Some(name), _) => name.text.clone(),
            (None, None) => label.to_owned(),
            (None, Some(ExprKind::Path(path))) => {
                format!("{label}_{}", dotted(path).replace('.', "_"))
            }
            _ => return Err(needs_name(span)),
        };
        Ok((Agg { func, arg: expr }, Column { name, ty }))
    }

    pub(super) fn condition(&mut self, expr: &ast::Expr) -> Result<Expr> {
        let (bound, ty) = self.expr(expr)?;
        if ty.as_ref().is_none_or(|ty| *ty == Type::Bool) {
            return Ok(bound);
        }
        Err(InputError::new("this is not a condition")
            .hint("compare it with a value: total > 100")
            .at(expr.span.clone()))
    }

    pub(super) fn expr(&mut self, expr: &ast::Expr) -> Result<Typed> {
        let span = &expr.span;
        match &expr.kind {
            ExprKind::Literal(literal) => {
                let Literal { value, ty, .. } = &**literal;
                if let Some(Type::Link(target)) = ty {
                    self.catalog.collection(target).map_err(|error| error.at(span.clone()))?;
                }
                Ok((Expr::Const(value.clone()), ty.clone().or_else(|| type_of(value))))
            }
            ExprKind::Path(path) => self.path(path),
            ExprKind::Not(inner) => {
                Ok((Expr::Not(Box::new(self.condition(inner)?)), Some(Type::Bool)))
            }
            ExprKind::Negate(inner) => {
                let (inner, ty) = self.expr(inner)?;
                if !ty.as_ref().is_none_or(is_number) {
                    return Err(InputError::new("only a number can be negative").at(span.clone()));
                }
                let zero = Expr::Const(Value::Int(0));
                match inner {
                    Expr::Const(value) => fold(BinaryOp::Sub, zero, Expr::Const(value), ty, span),
                    inner => Ok((Expr::Negate(Box::new(inner)), ty)),
                }
            }
            ExprKind::Binary(op @ (BinaryOp::And | BinaryOp::Or), l, r) => {
                let (l, r) = (self.condition(l)?, self.condition(r)?);
                Ok((Expr::Binary(*op, Box::new(l), Box::new(r)), Some(Type::Bool)))
            }
            ExprKind::Binary(op, l, r) => {
                let left = self.expr(l)?;
                let right = self.expr(r).map_err(|error| quote_hint(error, r))?;
                match op {
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        self.arithmetic(*op, left, right, span)
                    }
                    BinaryOp::Matches => self.matches(left, r, span),
                    BinaryOp::Contains | BinaryOp::StartsWith => {
                        if !is_text(left.1.as_ref()) || !is_text(right.1.as_ref()) {
                            let error = InputError::new("contains and starts_with need text");
                            return Err(error.at(span.clone()));
                        }
                        fold(*op, left.0, right.0, Some(Type::Bool), span)
                    }
                    _ => {
                        let (l, r) = unify(left, right, span, self.zone)?;
                        fold(*op, l, r, Some(Type::Bool), span)
                    }
                }
            }
            ExprKind::In(inner, list) => {
                let (inner, ty) = self.expr(inner)?;
                let mut values = Vec::with_capacity(list.len());
                for item in list {
                    let typed = self.expr(item).map_err(|error| quote_hint(error, item))?;
                    let sides = unify((inner.clone(), ty.clone()), typed, &item.span, self.zone)?;
                    let Expr::Const(value) = sides.1 else {
                        let error = InputError::new("a list can contain only values");
                        return Err(error.at(item.span.clone()));
                    };
                    match value {
                        // A moment is equal to a day only at its start.
                        Value::Timestamp(at) if ty == Some(Type::Date) => {
                            let date = self.zone.date(at);
                            if self.zone.midnight(date) == at {
                                values.push(Value::Date(date));
                            }
                        }
                        value => values.push(value),
                    }
                }
                Ok((Expr::In(Box::new(inner), values), Some(Type::Bool)))
            }
            ExprKind::Call(name, args) => self.call(name, args, span),
        }
    }

    /// Counts the patterns of the text, because each one needs memory and time to build.
    pub(super) fn count_patterns(&mut self, more: usize) -> Result<()> {
        self.patterns += more;
        if self.patterns <= MAX_PATTERNS {
            return Ok(());
        }
        Err(InputError::new(format!("a text can use at most {MAX_PATTERNS} patterns"))
            .hint("join patterns with |, as in \"DE.*|FR.*\""))
    }

    fn matches(&mut self, left: Typed, right: &ast::Expr, span: &Span) -> Result<Typed> {
        if !is_text(left.1.as_ref()) {
            return Err(InputError::new("matches needs text on its left side").at(span.clone()));
        }
        let at = &right.span;
        let ExprKind::Literal(literal) = &right.kind else { return Err(no_pattern(at)) };
        let Value::Str(text) = &literal.value else { return Err(no_pattern(at)) };
        self.count_patterns(1).map_err(|error| error.at(at.clone()))?;
        if self.for_patterns == Patterns::Skip {
            return Ok((Expr::Const(Value::Null), Some(Type::Bool)));
        }
        let pattern = literal.pattern(text).map_err(|error| {
            // A place in the pattern is a place in the query when the quotes are the only difference.
            let is_same = at.len() == text.len() + 2;
            let place = error.span.clone().filter(|_| is_same);
            let place = place.map(|p| at.start + 1 + p.start..at.start + 1 + p.end);
            InputError { span: Some(place.unwrap_or_else(|| at.clone())), ..error }
        })?;
        // Also a fixed text waits for the calculation, because only that has a time limit.
        let expr = Expr::Matches(Box::new(left.0), pattern);
        Ok((expr, Some(Type::Bool)))
    }

    /// Resolves a path. A column name can contain dots, so the longest match wins.
    fn path(&mut self, path: &[Name]) -> Result<Typed> {
        if let Some(event) = self.event {
            match path {
                [state, path @ ..]
                    if !path.is_empty() && matches!(state.text.as_str(), "old" | "new") =>
                {
                    let typed = event.value(Some(state), path)?;
                    self.note(state, Place::State { is_old: state.text == "old" });
                    self.note(&path[0], Place::of_field(event.source, &path[0].text)?);
                    return Ok(typed);
                }
                _ if self.source.is_none() => {
                    let typed = event.value(None, path)?;
                    self.note(&path[0], Place::of_field(event.source, &path[0].text)?);
                    return Ok(typed);
                }
                _ => {}
            }
        }
        let found = (1..=path.len()).rev().find_map(|n| {
            let name = dotted(&path[..n]);
            self.scope.iter().position(|c| c.name == name).map(|i| (i, n))
        });
        let Some((column, used)) = found else {
            return self.computed(path);
        };
        if let Some(source) = self.source {
            // Column 0 is the id. The name of a field has no dot, so it is the first part.
            let place = match column.checked_sub(1) {
                None => Place::Id(source.number),
                Some(f) => Place::Field(source.number, f),
            };
            self.note(&path[0], place);
        }
        let mut ty = self.scope[column].ty.clone();
        let mut hops = Vec::new();
        for (previous, name) in path[used - 1..].iter().zip(&path[used..]) {
            let Type::Link(target) = &ty else {
                let error = format!("'{}' is a {ty}, not a link", cut(&previous.text));
                return Err(InputError::new(error)
                    .hint("only a link can have a dot after it")
                    .at(name.span.clone()));
            };
            if name.text == ID {
                // The link value is the id, so no read is necessary. A client with a role can use it
                // also when it cannot see the target.
                let target = self.catalog.collections.iter().find(|c| c.name == *target);
                if let Some(number) = target.map(|target| target.number) {
                    self.note(name, Place::Id(number));
                }
                ty = Type::Int;
                continue;
            }
            let target = self.catalog.collection(target)?;
            let field = target.field(&name.text).map_err(|e| e.at(name.span.clone()))?;
            self.note(name, Place::Field(target.number, field));
            let tree =
                self.linked.iter().position(|c| c.name == target.name).unwrap_or_else(|| {
                    self.linked.push(target);
                    self.linked.len() - 1
                });
            hops.push(Hop { tree, field });
            ty = target.fields[field].ty.clone();
        }
        Ok((Expr::Column(column, hops), Some(ty)))
    }

    fn arithmetic(&self, op: BinaryOp, l: Typed, r: Typed, span: &Span) -> Result<Typed> {
        let ty = match (&l.1, &r.1) {
            (None, other) | (other, None) => other.clone(),
            (Some(a), Some(b)) if is_number(a) && is_number(b) && can_calculate(op, a, b) => {
                Some(match (a, b) {
                    (Type::Money(_), Type::Money(_)) if op != BinaryOp::Div => a.clone(),
                    (Type::Money(_), Type::Money(_)) => Type::Decimal,
                    (Type::Float, _) | (_, Type::Float) => Type::Float,
                    (Type::Decimal | Type::Money(_), _) | (_, Type::Decimal | Type::Money(_)) => {
                        Type::Decimal
                    }
                    _ if op == BinaryOp::Div => Type::Decimal,
                    _ => Type::Int,
                })
            }
            (Some(Type::Date), Some(Type::Date)) if op == BinaryOp::Sub => Some(Type::Int),
            (Some(a), Some(Type::Int))
                if a.is_time() && matches!(op, BinaryOp::Add | BinaryOp::Sub) =>
            {
                if *a != Type::Date {
                    return self.move_days(op, (l.0, a.clone()), r.0, span);
                }
                Some(a.clone())
            }
            (Some(a), Some(b)) => {
                return Err(InputError::new(format!("cannot calculate with {a} and {b}"))
                    .hint("numbers work together, and a date works with a number of days")
                    .at(span.clone()));
            }
        };
        fold(op, l.0, r.0, ty, span)
    }

    /// Moves a time by days of the calendar, so its local time stays the same.
    fn move_days(
        &self,
        op: BinaryOp,
        (at, ty): (Expr, Type),
        days: Expr,
        span: &Span,
    ) -> Result<Typed> {
        let ty = Some(ty);
        let zero = Expr::Const(Value::Int(0));
        let days = match (op, days) {
            (BinaryOp::Sub, days @ Expr::Const(_)) => fold(op, zero, days, None, span)?.0,
            (BinaryOp::Sub, days) => Expr::Negate(Box::new(days)),
            (_, days) => days,
        };
        Ok(match (at, days) {
            (Expr::Const(at), Expr::Const(days)) => {
                let moved = move_date(Step::Days, &at, &days, self.zone);
                (Expr::Const(moved.map_err(|error| error.at(span.clone()))?), ty)
            }
            (at, days) => (Expr::Move(Step::Days, Box::new(at), Box::new(days)), ty),
        })
    }

    /// `has(orders)` is true when an order links to the record. `has(orders.buyer)` selects one
    /// link when orders have more than one.
    fn has(&mut self, args: &[ast::Expr], span: &Span) -> Result<Expr> {
        let example = "users | where not has(orders) finds the users without orders";
        let Some(source) = self.source else {
            return Err(InputError::new("has() works only before select and agg")
                .hint("put the where stage first")
                .at(span.clone()));
        };
        let [ast::Expr { kind: ExprKind::Path(path), .. }] = args else {
            return Err(InputError::new("has() needs the name of a collection")
                .hint(example)
                .at(span.clone()));
        };
        let from = &path[0];
        let links = |c: &Collection| {
            let to_source = |f: &Field| f.ty == Type::Link(source.name.clone());
            (0..c.fields.len()).filter(|i| to_source(&c.fields[*i])).collect::<Vec<_>>()
        };
        let Ok(collection) = self.catalog.collection(&from.text) else {
            if source.field(&from.text).is_ok() {
                return Err(InputError::new(format!("'{}' is a field", from.text))
                    .hint(format!("to find records with a value, write {} != null", from.text))
                    .at(from.span.clone()));
            }
            let known = self.catalog.collections.iter().filter(|c| !links(c).is_empty());
            let error = InputError::unknown("collection", &from.text, known.map(|c| &*c.name));
            return Err(error.at(from.span.clone()));
        };
        let found = links(collection);
        let field = match (path.as_slice(), found.as_slice()) {
            ([_], [field]) => *field,
            ([_, name], _) => {
                let field = collection.field(&name.text).map_err(|e| e.at(name.span.clone()))?;
                if !found.contains(&field) {
                    let text = format!("'{}' is not a link to {}", dotted(path), source.name);
                    return Err(InputError::new(text).at(span.clone()));
                }
                field
            }
            (_, []) => {
                let text = format!("{} have no link to {}", collection.name, source.name);
                return Err(InputError::new(text).hint(example).at(from.span.clone()));
            }
            _ => {
                let names: Vec<_> = found.iter().map(|f| &*collection.fields[*f].name).collect();
                let text = format!("{} have more than one link: {}", from.text, names.join(", "));
                return Err(InputError::new(text)
                    .hint(format!("select one: has({}.{})", from.text, names[0]))
                    .at(span.clone()));
            }
        };
        self.note(from, Place::LinkFrom(collection.number, field));
        if let Some(name) = path.get(1) {
            self.note(name, Place::Field(collection.number, field));
        }
        let same = |r: &(&Collection, usize)| r.0.number == collection.number && r.1 == field;
        let position = self.reverse.iter().position(same).unwrap_or_else(|| {
            self.reverse.push((collection, field));
            self.reverse.len() - 1
        });
        Ok(Expr::Has(position))
    }

    fn call(&mut self, name: &Name, args: &[ast::Expr], span: &Span) -> Result<Typed> {
        let lower = name.text.to_lowercase();
        self.uses_clock |= matches!(lower.as_str(), "today" | "now");
        match (lower.as_str(), args) {
            ("today", []) => {
                return Ok((Expr::Const(Value::Date(self.zone.today())), Some(Type::Date)));
            }
            ("now", []) => {
                let now = Value::Timestamp(Timestamp::now());
                return Ok((Expr::Const(now), Some(Type::Timestamp)));
            }
            ("me", []) => {
                let Some(user) = &self.user else {
                    return Err(
                        InputError::new("me() works only in the rule of a role").at(span.clone())
                    );
                };
                return Ok((Expr::Const(Value::Str(user.clone().into())), Some(Type::String)));
            }
            ("has", args) => return Ok((self.has(args, span)?, Some(Type::Bool))),
            _ => {}
        }
        if find_aggregate(&lower).is_some() {
            return Err(InputError::new(format!("{lower}() works only in agg"))
                .hint(format!("for example: orders | agg {lower}(total)"))
                .at(span.clone()));
        }
        let args = args.iter().map(|arg| self.expr(arg)).collect::<Result<_>>()?;
        functions::bind(name, args, span, self.zone)
    }
}

/// Amounts of one currency have a sum, a difference and a ratio, but no product.
fn can_calculate(op: BinaryOp, a: &Type, b: &Type) -> bool {
    match (a, b) {
        (Type::Money(a), Type::Money(b)) => a == b && op != BinaryOp::Mul,
        _ => true,
    }
}

fn find_aggregate(name: &str) -> Option<(&'static str, AggFunc)> {
    AGGREGATES.into_iter().find(|(known, _)| known.eq_ignore_ascii_case(name))
}

pub(super) fn dotted(path: &[Name]) -> String {
    let names: Vec<&str> = path.iter().map(|name| name.text.as_str()).collect();
    names.join(".")
}

fn add_column(columns: &mut Vec<Column>, column: Column, span: &Span) -> Result<()> {
    if columns.iter().any(|c| c.name == column.name) {
        return Err(InputError::new(format!("two columns have the name '{}'", cut(&column.name)))
            .hint("give one a different name: other = ...")
            .at(span.clone()));
    }
    columns.push(column);
    Ok(())
}

fn needs_name(span: &Span) -> InputError {
    InputError::new("this column needs a name")
        .hint("write name = expression, for example: cost = price * quantity")
        .at(span.clone())
}

fn has_order(ty: Option<&Type>, action: &str, span: &Span) -> Result<()> {
    if let Some(ty) = ty.filter(|ty| !ty.has_order()) {
        return Err(InputError::new(format!("cannot {action} a {ty} field")).at(span.clone()));
    }
    Ok(())
}

/// `status = paid` usually means the text "paid".
fn quote_hint(error: InputError, expr: &ast::Expr) -> InputError {
    match &expr.kind {
        ExprKind::Path(path) if path.len() == 1 => {
            let hint = format!("put text in quotes: \"{}\"", cut(&path[0].text));
            InputError { hint: Some(hint), ..error }
        }
        _ => error,
    }
}
