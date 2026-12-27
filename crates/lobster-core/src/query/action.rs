//! Writes in LobsterQuery: `insert`, `update` and `delete`, and the rule of a trigger.
//!
//! An action has no loop and no variable. It is bound again for each run, with the values of the
//! record that started it as constants. Thus the planner can use an index for them.

use super::ast::{BinaryOp, Expr as Ast, ExprKind, Name};
use super::bind::{Binder, Bound, Patterns, Result, Stage, Typed};
use super::budget::{Budget, Deadline, Work};
use super::exec::matching_ids;
use super::expr::{Expr, Links};
use super::formula::{NewRecord, assignable, no_links_until, own_record};
use super::names::{Place, Use, is_same_expr, is_same_list, is_same_option};
use super::parser::{Parser, whole};
use super::{QueryOptions, plan};
use crate::database::View;
use crate::error::InputError;
use crate::{Catalog, Collection, Field, ID, Type, Value, Zone};

/// The most actions of one rule.
const MAX_ACTIONS: usize = 20;

/// What happened to the record that starts a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    Insert,
    Update,
    Delete,
}

/// The text `on update when total > 100 do insert notes { order: id }`, without checked types.
pub(crate) struct Rule {
    events: Vec<On>,
    condition: Option<Ast>,
    pub(crate) actions: Vec<Action>,
}

pub(crate) struct Action {
    kind: Kind,
    target: Name,
    /// Which records change. An insert has none.
    condition: Option<Ast>,
    values: Vec<(Name, Ast)>,
    /// The positions of the collections whose indexes the search for the records can use.
    pub(crate) reads: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Insert,
    Update,
    Delete,
}

/// The record that starts an action, before and after the write. A state that does not exist gives
/// null for each field.
#[derive(Clone, Copy)]
pub(crate) struct Event<'e> {
    pub(crate) source: &'e Collection,
    pub(crate) id: u64,
    pub(crate) old: Option<&'e [Value<'static>]>,
    pub(crate) new: Option<&'e [Value<'static>]>,
    /// Whether at least one event of the rule has this state.
    has_old: bool,
    has_new: bool,
    /// There is no record, and only the types count.
    is_check: bool,
}

/// The writes of an action, for a transaction. The names and the types are correct.
pub(crate) enum Write {
    Insert(String, Vec<(usize, Value<'static>)>),
    Update(String, Vec<u64>, Set),
    Delete(String, Vec<u64>),
}

/// The new values of an update. Each record calculates them from its own fields.
pub(crate) struct Set {
    values: Vec<(usize, Expr)>,
    zone: Zone,
}

impl Set {
    pub(crate) fn of(
        &self,
        id: u64,
        record: &[Value<'_>],
        fields: &[Field],
        end: Deadline,
    ) -> crate::Result<Vec<(usize, Value<'static>)>> {
        let (row, links) = (NewRecord { id, values: record }, no_links_until(self.zone, end));
        let one = |(f, expr): &(usize, Expr)| {
            Ok((*f, fields[*f].take(expr.eval(&row, &links)?.into_owned(), self.zone)?))
        };
        self.values.iter().map(one).collect()
    }
}

pub(crate) fn rule(text: &str) -> Result<Rule> {
    whole(text, Parser::rule, "the end of the rule")
}

/// Reads `update orders where id = 7 set status = "paid"`, without checked types.
pub(crate) fn actions(text: &str) -> Result<Vec<Action>> {
    whole(text, Parser::actions, "the end of the action")
}

/// Returns `true` when an `update` or a `delete` of the text has the condition `true`, so it is for all
/// records. The text is actions, or the rule of a trigger or a scheduled action.
pub fn is_for_all(text: &str) -> Result<bool> {
    let is_for_all = |action: &Action| matches!(&action.condition, Some(Ast { kind: ExprKind::Literal(value), .. }) if value.value == Value::Bool(true));
    let actions = actions(text)
        .or_else(|_| rule(text).map(|rule| rule.actions))
        .or_else(|_| plan(text).map(|plan| plan.actions))?;
    Ok(actions.iter().any(is_for_all))
}

impl Parser {
    fn rule(&mut self) -> Result<Rule> {
        const EXAMPLE: &str = "for example: on update when status = \"paid\" do insert payments \
                               { order: id, amount: total }";
        if !self.eat_word("on") {
            return Err(self.unexpected("'on'").hint(EXAMPLE));
        }
        let events = self.list(|parser| {
            for (word, event) in
                [("insert", On::Insert), ("update", On::Update), ("delete", On::Delete)]
            {
                if parser.eat_word(word) {
                    return Ok(event);
                }
            }
            Err(parser.unexpected("insert, update or delete").hint(EXAMPLE))
        })?;
        let condition = if self.eat_word("when") { Some(self.expr()?) } else { None };
        if !self.eat_word("do") {
            return Err(self.unexpected("'do' and an action").hint(EXAMPLE));
        }
        Ok(Rule { events, condition, actions: self.actions()? })
    }

    pub(super) fn actions(&mut self) -> Result<Vec<Action>> {
        let mut actions = vec![self.action()?];
        while self.eat(";") && !self.is_end() {
            actions.push(self.action()?);
        }
        if actions.len() > MAX_ACTIONS {
            return Err(InputError::new(format!("a rule can have at most {MAX_ACTIONS} actions")));
        }
        Ok(actions)
    }

    fn action(&mut self) -> Result<Action> {
        let kind = if self.eat_word("insert") {
            Kind::Insert
        } else if self.eat_word("update") {
            Kind::Update
        } else if self.eat_word("delete") {
            Kind::Delete
        } else {
            let hint = "for example: update stock where id = new.product set count = count - 1";
            return Err(self.unexpected("insert, update or delete").hint(hint));
        };
        let target = self.name()?;
        if kind == Kind::Insert {
            self.expect("{")?;
            let values = self.list(|parser| parser.assignment(":"))?;
            self.expect("}")?;
            return Ok(Action { kind, target, condition: None, values, reads: Vec::new() });
        }
        if !self.eat_word("where") {
            let hint = "to change all records, write: where true";
            return Err(self.unexpected("'where'").hint(hint));
        }
        let condition = Some(self.expr()?);
        let values = match kind {
            Kind::Update if self.eat_word("set") => self.list(|parser| parser.assignment("="))?,
            Kind::Update => return Err(self.unexpected("'set' and the new values")),
            _ => Vec::new(),
        };
        Ok(Action { kind, target, condition, values, reads: Vec::new() })
    }

    fn assignment(&mut self, symbol: &str) -> Result<(Name, Ast)> {
        let name = self.name()?;
        self.expect(symbol)?;
        Ok((name, self.expr()?))
    }
}

impl Rule {
    pub(crate) fn is_on(&self, event: On) -> bool {
        self.events.contains(&event)
    }

    pub(crate) fn event<'e>(
        &self,
        source: &'e Collection,
        id: u64,
        old: Option<&'e [Value<'static>]>,
        new: Option<&'e [Value<'static>]>,
    ) -> Event<'e> {
        let has_old = self.events.iter().any(|event| *event != On::Insert);
        let has_new = self.events.iter().any(|event| *event != On::Delete);
        Event { source, id, old, new, has_old, has_new, is_check: false }
    }

    /// Checks all names and types. No record is necessary for this.
    pub(crate) fn check(&mut self, catalog: &Catalog, source: &Collection) -> Result<()> {
        let event = Event { is_check: true, ..self.event(source, 0, None, None) };
        let zone = catalog.zone()?;
        self.bind_condition(catalog, zone, event)?;
        self.actions.iter_mut().try_for_each(|action| action.check(catalog, zone, Some(event)))
    }

    fn bind_condition(&self, catalog: &Catalog, zone: Zone, event: Event<'_>) -> Result<Expr> {
        let Some(condition) = &self.condition else { return Ok(Expr::Const(Value::Bool(true))) };
        Binder::for_action(catalog, None, Some(event), zone).condition(condition)
    }

    /// The names in the rule, with what they mean.
    pub(super) fn uses(&self, catalog: &Catalog, source: &Collection) -> Result<Vec<Use>> {
        let event = Event { is_check: true, ..self.event(source, 0, None, None) };
        let zone = catalog.zone()?;
        let mut uses = Vec::new();
        if let Some(condition) = &self.condition {
            let mut binder = Binder::for_action(catalog, None, Some(event), zone);
            binder.for_patterns = Patterns::Skip;
            binder.condition(condition)?;
            uses = binder.uses;
        }
        for action in &self.actions {
            uses.extend(action.bind(catalog, zone, Some(event), Patterns::Skip)?.uses);
        }
        Ok(uses)
    }

    /// Compares all but the names, see `query/names.rs`.
    pub(super) fn has_same_parts(&self, other: &Self) -> bool {
        let Self { events, condition, actions } = self;
        *events == other.events
            && is_same_option(condition.as_ref(), other.condition.as_ref(), is_same_expr)
            && is_same_list(actions, &other.actions, Action::has_same_parts)
    }

    /// Whether the rule has work for this record.
    pub(crate) fn applies(
        &self,
        catalog: &Catalog,
        event: Event<'_>,
        end: Deadline,
    ) -> crate::Result<bool> {
        let zone = catalog.zone()?;
        let condition = self.bind_condition(catalog, zone, event)?;
        condition.is_true(&NewRecord { id: 0, values: &[] }, &no_links_until(zone, end))
    }
}

/// An action with checked types.
struct BoundAction<'c> {
    target: &'c Collection,
    values: Vec<(usize, Expr)>,
    /// Finds the records of an update or a delete.
    records: Option<Bound<'c>>,
    uses: Vec<Use>,
}

impl Action {
    /// Compares all but the names, see `query/names.rs`.
    pub(super) fn has_same_parts(&self, other: &Self) -> bool {
        // The target and the names of the values are in the list of names. `reads` follows from the rest.
        let Self { kind, target: _, condition, values, reads: _ } = self;
        *kind == other.kind
            && is_same_option(condition.as_ref(), other.condition.as_ref(), is_same_expr)
            && is_same_list(values, &other.values, |(_, a), (_, b)| is_same_expr(a, b))
    }

    /// Returns `true` when this adds a record to the collection and gives no value to the field.
    pub(crate) fn inserts_without(&self, collection: &str, field: &str) -> bool {
        self.kind == Kind::Insert
            && self.target.text == collection
            && self.values.iter().all(|(name, _)| name.text != field)
    }

    fn bind<'c>(
        &self,
        catalog: &'c Catalog,
        zone: Zone,
        event: Option<Event<'c>>,
        patterns: Patterns,
    ) -> Result<BoundAction<'c>> {
        let target = catalog
            .collection(&self.target.text)
            .map_err(|error| error.at(self.target.span.clone()))?;
        if target.memory {
            let error = format!("a rule cannot write to {}", target.name);
            let hint = "it is the memory of the database, and only remember and forget write to it";
            return Err(InputError::new(error).hint(hint).at(self.target.span.clone()));
        }
        // The values of an insert use the record of the event, and there is no other one.
        let scope = (self.kind != Kind::Insert).then_some(target);
        let mut binder = Binder::for_action(catalog, scope, event, zone);
        binder.for_patterns = patterns;
        binder.note(&self.target, Place::Collection(target.number));
        let mut values: Vec<(usize, Expr)> = Vec::with_capacity(self.values.len());
        for (name, value) in &self.values {
            let f = target.field(&name.text).map_err(|error| error.at(name.span.clone()))?;
            if values.iter().any(|(other, _)| *other == f) {
                let error = InputError::new(format!("'{}' has two values", name.text));
                return Err(error.at(name.span.clone()));
            }
            binder.note(name, Place::Field(target.number, f));
            let (expr, ty) = binder.expr(value)?;
            assignable(&expr, ty.as_ref(), &target.fields[f], zone)
                .map_err(|error| error.at(value.span.clone()))?;
            values.push((f, expr));
        }
        own_record(&binder)?;
        let mut uses = binder.uses;
        let Some(condition) = &self.condition else {
            return Ok(BoundAction { target, values, records: None, uses });
        };
        if event.is_some() {
            own_id(condition)?;
        }
        let mut binder = Binder::for_action(catalog, scope, event, zone);
        binder.for_patterns = patterns;
        let filter = Stage::Filter(binder.condition(condition)?);
        uses.append(&mut binder.uses);
        let records = Bound {
            source: target,
            linked: binder.linked,
            reverse: binder.reverse,
            moment: None,
            // Only the ids are necessary.
            stages: vec![filter, Stage::Project(Vec::new())],
            columns: Vec::new(),
            shows: None,
        };
        Ok(BoundAction { target, values, records: Some(records), uses })
    }

    /// The names in an action without an event.
    pub(super) fn uses(&self, catalog: &Catalog, zone: Zone) -> Result<Vec<Use>> {
        Ok(self.bind(catalog, zone, None, Patterns::Skip)?.uses)
    }

    /// Checks all names and types, and finds the collections that the action reads.
    pub(crate) fn check(
        &mut self,
        catalog: &Catalog,
        zone: Zone,
        event: Option<Event<'_>>,
    ) -> Result<()> {
        let bound = self.bind(catalog, zone, event, Patterns::Build)?;
        let mut names = Vec::new();
        if let Some(records) = &bound.records {
            names.push(&bound.target.name);
            names.extend(records.linked.iter().map(|c| &c.name));
            names.extend(records.reverse.iter().map(|(c, _)| &c.name));
        }
        self.reads = names.into_iter().map(|name| catalog.position(name)).collect::<Result<_>>()?;
        Ok(())
    }

    /// Finds what the action writes. It is an error when this is more than `limit` records.
    pub(crate) fn writes(
        &self,
        view: &dyn View,
        catalog: &Catalog,
        zone: Zone,
        event: Option<Event<'_>>,
        limit: usize,
        options: &QueryOptions,
    ) -> crate::Result<Write> {
        let budget = Budget::new(options);
        let BoundAction { target, values, records, uses: _ } =
            self.bind(catalog, zone, event, Patterns::Build)?;
        let name = target.name.clone();
        let Some(mut records) = records else {
            let links = no_links_until(zone, budget.deadline);
            let row = NewRecord { id: 0, values: &[] };
            let one = |(f, expr): (usize, Expr)| {
                let value = expr.eval(&row, &links)?.into_owned();
                Ok((f, target.fields[f].take(value, zone)?))
            };
            let values = values.into_iter().map(one).collect::<crate::Result<_>>()?;
            return Ok(Write::Insert(name, values));
        };
        let trees = records.linked.iter().map(|c| Ok((*c, view.records(c)?)));
        let trees = trees.collect::<crate::Result<_>>()?;
        let reverse = records.reverse.iter().map(|(c, field)| view.tree(&c.index_tree(*field)));
        let mut links = Links::new(trees, reverse.collect::<crate::Result<_>>()?, zone);
        let mut work = Work::new(budget.clone());
        work.budget.take_patterns(records.pattern_memory())?;
        *links.budget.get_mut() = budget;
        let (access, _) = plan::plan(view, &mut records, &links, &mut work)?;
        let filters: Vec<Expr> = records
            .stages
            .into_iter()
            .filter_map(|stage| if let Stage::Filter(expr) = stage { Some(expr) } else { None })
            .collect();
        let ids = matching_ids(view, target, &access, &filters, &links, &mut work, limit)?;
        let ids = ids.ok_or_else(|| {
            InputError::new(format!("the action changes too many records of {name}"))
                .hint("use a condition that selects fewer records")
        })?;
        Ok(match self.kind {
            Kind::Update => Write::Update(name, ids, Set { values, zone }),
            _ => Write::Delete(name, ids),
        })
    }
}

/// Refuses `delete payments where order = id`. The author means the id of the record that starts the
/// trigger, but `id` is the one of the payment.
fn own_id(condition: &Ast) -> Result<()> {
    let bare = |expr: &Ast| match &expr.kind {
        ExprKind::Path(path) if path.len() == 1 => Some(path[0].text == ID),
        _ => None,
    };
    match &condition.kind {
        ExprKind::Binary(BinaryOp::And | BinaryOp::Or, l, r) => {
            own_id(l)?;
            own_id(r)
        }
        ExprKind::Not(inner) => own_id(inner),
        ExprKind::Binary(_, l, r) => match (bare(l), bare(r)) {
            (Some(true), Some(_)) | (Some(_), Some(true)) => {
                Err(InputError::new("'id' is here the id of the record that changes")
                    .hint("for the record that starts the trigger, write new.id or old.id")
                    .at(condition.span.clone()))
            }
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

impl Event<'_> {
    /// The value of `status`, `new.status` or `old.status`, as a constant.
    pub(super) fn value(&self, state: Option<&Name>, path: &[Name]) -> Result<Typed> {
        let name = &path[0];
        if let Some(next) = path.get(1) {
            return Err(InputError::new("a trigger uses only the fields of its own record")
                .hint(format!("{} without a dot after it is the id of the other one", name.text))
                .at(next.span.clone()));
        }
        // After a delete, the record is the old one.
        let is_old = state.map_or(!self.has_new, |state| state.text == "old");
        if !(if is_old { self.has_old } else { self.has_new }) {
            let error = if is_old { "a new record has no old values" } else { "no new values" };
            let span = state.map_or(&name.span, |state| &state.span);
            return Err(InputError::new(error).at(span.clone()));
        }
        // A rule for more than one event has the fields without a word of the state that exists.
        let values = match state {
            Some(_) if is_old => self.old,
            Some(_) => self.new,
            None => self.new.or(self.old),
        };
        if self.is_check {
            // No one evaluates this column. It only stands for a value that is not known yet.
            let ty = match name.text.as_str() {
                ID => Type::Int,
                field => {
                    let f = self.source.field(field).map_err(|e| e.at(name.span.clone()))?;
                    self.source.fields[f].ty.clone()
                }
            };
            return Ok((Expr::Column(0, Vec::new()), Some(ty)));
        }
        if name.text == ID {
            let id = if values.is_some() { Value::Int(self.id as i64) } else { Value::Null };
            return Ok((Expr::Const(id), Some(Type::Int)));
        }
        let f = self.source.field(&name.text).map_err(|error| error.at(name.span.clone()))?;
        let value = values.map_or(Value::Null, |values| values[f].clone());
        Ok((Expr::Const(value), Some(self.source.fields[f].ty.clone())))
    }
}
