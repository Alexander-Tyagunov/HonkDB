//! What each name in a rule of the schema means, as numbers and places.
//!
//! A rule is a text with names, and records use numbers. So a rule means the same after a change of the
//! schema when its syntax tree is the same and each of its names stands for the same place. The types of
//! the fields and the time zone are not a part of this: who compares two rules also looks at them.

use std::collections::BTreeMap;

use super::action::{self, Rule};
use super::ast::{Expr, ExprKind, Span};
use super::bind::Result;
use super::every::{self, Plan};
use super::formula;
use super::grant::{Grant, grants};
use super::parser;
use crate::error::InputError;
use crate::{Catalog, Collection};

/// What a name stands for. A collection has its number here, and a field its position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The word `old` or `new` before a field in a trigger.
    State {
        is_old: bool,
    },
    Collection(u32),
    /// `has(orders)`: the name of the collection selects this link.
    LinkFrom(u32, usize),
    Id(u32),
    Field(u32, usize),
    Computed(u32, usize),
}

/// A name in the text of a rule.
#[derive(Clone, Debug)]
pub(crate) struct Use {
    pub(super) span: Span,
    pub(super) place: Place,
}

impl Place {
    pub(super) fn of_field(collection: &Collection, name: &str) -> Result<Self> {
        if name == crate::ID {
            return Ok(Self::Id(collection.number));
        }
        Ok(Self::Field(collection.number, collection.field(name)?))
    }

    /// The name in this schema. `None` for a word that never changes, and for a place that is gone.
    fn name(self, catalog: &Catalog) -> Option<&str> {
        let find = |number| catalog.collections.iter().find(|c| c.number == number);
        match self {
            Self::State { .. } | Self::Id(_) => None,
            Self::Collection(c) | Self::LinkFrom(c, _) => find(c).map(|c| c.name.as_str()),
            Self::Field(c, f) => find(c)?.fields.get(f).map(|field| field.name.as_str()),
            Self::Computed(c, f) => find(c)?.computed.get(f).map(|field| field.name.as_str()),
        }
    }
}

/// The kinds of rules with an expression for the records of one collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FormulaKind {
    Check,
    /// A computed field or a calculated default. It cannot use a computed field.
    Calculation,
}

enum Tree {
    Formula(Expr),
    Trigger(Rule),
    Schedule(Plan),
    Role(Vec<Grant>),
}

/// A rule with the place of each of its names.
pub(crate) struct Resolved {
    tree: Tree,
    uses: Vec<Use>,
}

impl Resolved {
    pub(crate) fn formula(
        catalog: &Catalog,
        source: &Collection,
        kind: FormulaKind,
        text: &str,
    ) -> Result<Self> {
        let expr = parser::formula(text)?;
        let uses = formula::uses(catalog, source, &expr, kind == FormulaKind::Calculation, None)?;
        Ok(Self { tree: Tree::Formula(expr), uses })
    }

    pub(crate) fn trigger(catalog: &Catalog, source: &Collection, text: &str) -> Result<Self> {
        let rule = action::rule(text)?;
        let uses = rule.uses(catalog, source)?;
        Ok(Self { tree: Tree::Trigger(rule), uses })
    }

    pub(crate) fn schedule(catalog: &Catalog, text: &str) -> Result<Self> {
        let plan = every::plan(text)?;
        let uses = plan.uses(catalog)?;
        Ok(Self { tree: Tree::Schedule(plan), uses })
    }

    pub(crate) fn role(catalog: &Catalog, text: &str) -> Result<Self> {
        let grants = grants(text)?;
        let mut uses = Vec::new();
        for grant in &grants {
            for name in &grant.names {
                let collection = catalog.collection(&name.text)?;
                let place = Place::Collection(collection.number);
                uses.push(Use { span: name.span.clone(), place });
                // One condition can be for more than one collection, and its names can mean another
                // field in each of them.
                if let Some(condition) = &grant.condition {
                    let user = Some("me".to_owned());
                    uses.extend(formula::uses(catalog, collection, condition, false, user)?);
                }
            }
        }
        Ok(Self { tree: Tree::Role(grants), uses })
    }

    /// The places of all names, in the order of the text.
    pub(crate) fn places(&self) -> impl Iterator<Item = Place> + '_ {
        self.uses.iter().map(|one| one.place)
    }

    /// Returns `true` for a role that shows or changes only some records of a collection.
    pub(crate) fn has_condition(&self) -> bool {
        matches!(&self.tree, Tree::Role(grants) if grants.iter().any(|g| g.condition.is_some()))
    }

    /// Returns `true` when both rules have the same parts in the same order, and the same places.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.has_same_tree(other)
            && is_same_list(&self.uses, &other.uses, |a, b| a.place == b.place)
    }

    /// The same for the same rule in two schemas, but a computed field can have another position when it
    /// keeps its name: nothing in the file uses its position.
    pub(crate) fn is_same_in(&self, before: &Catalog, other: &Self, after: &Catalog) -> bool {
        let is_same_place = |a: &Use, b: &Use| match (a.place, b.place) {
            (Place::Computed(c, _), Place::Computed(d, _)) => {
                c == d && a.place.name(before) == b.place.name(after)
            }
            (a, b) => a == b,
        };
        self.has_same_tree(other) && is_same_list(&self.uses, &other.uses, is_same_place)
    }

    fn has_same_tree(&self, other: &Self) -> bool {
        match (&self.tree, &other.tree) {
            (Tree::Formula(a), Tree::Formula(b)) => is_same_expr(a, b),
            (Tree::Trigger(a), Tree::Trigger(b)) => a.has_same_parts(b),
            (Tree::Schedule(a), Tree::Schedule(b)) => a.has_same_parts(b),
            (Tree::Role(a), Tree::Role(b)) => is_same_list(a, b, Grant::has_same_parts),
            (Tree::Formula(_) | Tree::Trigger(_) | Tree::Schedule(_) | Tree::Role(_), _) => false,
        }
    }

    /// The text with the names of another schema. `text` is the one that this rule comes from.
    ///
    /// Resolve the new text and compare it with [`Self::is_same`]: a new name can have another meaning
    /// at its place, such as a word of LobsterQuery.
    pub(crate) fn renamed(&self, text: &str, after: &Catalog) -> Result<String> {
        let mut words: BTreeMap<usize, (usize, &str)> = BTreeMap::new();
        for Use { span, place } in &self.uses {
            let Some(name) = place.name(after) else { continue };
            let before = words.insert(span.start, (span.end, name));
            if before.is_some_and(|(_, other)| other != name) {
                let error = "one name in the rule stands for fields of more than one collection";
                return Err(InputError::new(error)
                    .hint("the owner can write one part of the rule for each collection first"));
            }
        }
        let mut new = text.to_owned();
        for (start, (end, name)) in words.into_iter().rev() {
            new.replace_range(start..end, name);
        }
        Ok(new)
    }
}

pub(super) fn is_same_list<T>(a: &[T], b: &[T], is_same: impl Fn(&T, &T) -> bool) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_same(a, b))
}

pub(super) fn is_same_option<T>(
    a: Option<&T>,
    b: Option<&T>,
    is_same: impl Fn(&T, &T) -> bool,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => is_same(a, b),
        (None, Some(_)) | (Some(_), None) => false,
    }
}

/// Compares two trees without the names of fields and collections, whose places are in
/// [`Resolved::uses`].
///
/// The first match names each kind, so a new one does not compile before somebody decides how to
/// compare it.
pub(super) fn is_same_expr(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Literal(a), ExprKind::Literal(b)) => a == b,
        (ExprKind::Path(a), ExprKind::Path(b)) => a.len() == b.len(),
        (ExprKind::Not(a), ExprKind::Not(b)) | (ExprKind::Negate(a), ExprKind::Negate(b)) => {
            is_same_expr(a, b)
        }
        (ExprKind::Binary(op, l, r), ExprKind::Binary(other, l2, r2)) => {
            op == other && is_same_expr(l, l2) && is_same_expr(r, r2)
        }
        (ExprKind::In(a, list), ExprKind::In(b, other)) => {
            is_same_expr(a, b) && is_same_list(list, other, is_same_expr)
        }
        (ExprKind::Call(name, args), ExprKind::Call(other, others)) => {
            name.text == other.text && is_same_list(args, others, is_same_expr)
        }
        (
            ExprKind::Literal(_)
            | ExprKind::Path(_)
            | ExprKind::Not(_)
            | ExprKind::Negate(_)
            | ExprKind::Binary(..)
            | ExprKind::In(..)
            | ExprKind::Call(..),
            _,
        ) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, Type};

    fn schema(customer: &str, name: &str, order: &str, buyer: &str) -> Catalog {
        let mut catalog = Catalog::default();
        let fields = vec![Field::new(name, Type::String), Field::new("active", Type::Bool)];
        catalog.add(customer, fields).expect("a collection");
        let link = Type::Link(customer.to_owned());
        let fields = vec![Field::new(buyer, link), Field::new("name", Type::String)];
        catalog.add(order, fields).expect("a collection");
        catalog
    }

    #[test]
    fn only_the_names_of_the_changed_places_change() {
        let before = schema("customers", "name", "orders", "customer");
        let after = schema("clients", "title", "sales", "buyer");
        let text = r#"on insert, update when new.name = "name" do update customers where id = new.customer and name != "customers" set name = new.name; insert orders { customer: customer, name: "customer" }"#;
        let new = r#"on insert, update when new.name = "name" do update clients where id = new.buyer and title != "customers" set title = new.name; insert sales { buyer: buyer, name: "customer" }"#;
        let old = Resolved::trigger(&before, &before.collections[1], text).expect("a rule");
        assert_eq!(old.renamed(text, &after).expect("a text"), new);
        let same = Resolved::trigger(&after, &after.collections[1], new).expect("a rule");
        assert!(old.is_same(&same));
    }

    #[test]
    fn a_link_path_and_has_change_too() {
        let before = schema("customers", "name", "orders", "customer");
        let after = schema("clients", "title", "sales", "buyer");
        let text = r#"every day at 09:00 do delete orders where customer.name = "x"; update customers where not has(orders) and not has(orders.customer) set active = false"#;
        let new = r#"every day at 09:00 do delete sales where buyer.title = "x"; update clients where not has(sales) and not has(sales.buyer) set active = false"#;
        let old = Resolved::schedule(&before, text).expect("a rule");
        assert_eq!(old.renamed(text, &after).expect("a text"), new);
        assert!(old.is_same(&Resolved::schedule(&after, new).expect("a rule")));
    }

    #[test]
    fn one_name_for_two_collections_must_stay_one_name() {
        let before = schema("customers", "name", "orders", "customer");
        let text = r#"read customers, orders where name = "x""#;
        let old = Resolved::role(&before, text).expect("a rule");
        assert_eq!(old.renamed(text, &before).expect("a text"), text);
        let after = schema("customers", "title", "orders", "customer");
        assert!(old.renamed(text, &after).is_err());
    }

    #[test]
    fn another_place_value_or_order_is_another_rule() {
        let catalog = schema("customers", "name", "orders", "customer");
        let read = |text: &str| {
            let source = &catalog.collections[1];
            Resolved::formula(&catalog, source, FormulaKind::Check, text).expect("a rule")
        };
        let rule = read(r#"name = "a" and customer = 1"#);
        assert!(rule.is_same(&read(r#"name  =  "a"  and (customer = 1)"#)));
        for other in [
            r#"name = "b" and customer = 1"#,
            r#"name != "a" and customer = 1"#,
            r#"name = "a" or customer = 1"#,
            r#"customer = 1 and name = "a""#,
            r#"name = "a" and id = 1"#,
            r#"name = "a""#,
        ] {
            assert!(!rule.is_same(&read(other)), "{other}");
        }
        // The same number with another type.
        assert!(!read("id = 1").is_same(&read("id = 1.0")));
    }
}
