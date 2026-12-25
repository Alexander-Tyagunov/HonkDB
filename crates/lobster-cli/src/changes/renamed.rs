//! Renames in the answer to a write.

use lobster_core::{FullRecord, Renamed};
use serde_json::{Value as Json, json};

use super::Saved;

const OUTSIDE: &str = "names outside the database do not change: programs, import recipes, frames \
    and SDK code. The messages of checks also keep the old name";
const FIRST: &str = "this is the first rename or removal of a field or collection in the file. Older \
    LobsterDB versions cannot open the file afterwards";
const REUSED: &str = "a published frame or a program that still uses the old name gets the data of \
    another field or collection";

/// The renames of one request, in their order.
#[derive(Default)]
pub struct Renames {
    all: Vec<Renamed>,
    /// The owner permitted an old name again.
    pub has_reused: bool,
    /// The request adds the first old name to the file.
    pub is_first: bool,
}

fn line(one: &Renamed, is_owner: bool) -> Json {
    let mut line = json!({
        "collection": one.collection, "field": one.field, "to": one.to,
        "rules_changed": one.rule_count, "links_changed": one.links,
    });
    if is_owner {
        line["rules"] = json!(one.rules);
        if !one.roles_not_changed.is_empty() {
            line["roles_not_changed"] = json!(one.roles_not_changed);
        }
    }
    line
}

impl Renames {
    /// The members of the answer, each with a comma at its end.
    pub fn members(&self, is_dry: bool, is_owner: bool) -> String {
        let mut members = String::new();
        if !self.all.is_empty() {
            let lines: Json = self.all.iter().map(|one| line(one, is_owner)).collect();
            members.push_str(&format!(r#""renamed":{lines},"#));
        }
        if !is_dry {
            return members;
        }
        let notes = [
            ("outside", OUTSIDE, !self.all.is_empty()),
            ("older_versions", FIRST, self.is_first),
            ("reuse_risk", REUSED, self.has_reused && is_owner),
        ];
        for (name, text, _) in notes.into_iter().filter(|(.., is_shown)| *is_shown) {
            members.push_str(&format!(r#""{name}":{},"#, json!(text)));
        }
        members
    }

    /// Gives a record from before the request the field names of now. `collection` is the name from
    /// before.
    pub fn with_new_names(&self, collection: &str, mut record: FullRecord) -> FullRecord {
        let mut collection = collection;
        for one in &self.all {
            if one.collection != collection {
                continue;
            }
            let Some(old) = &one.field else {
                collection = &one.to;
                continue;
            };
            if let Some((name, _)) = record.iter_mut().find(|(name, _)| name == old) {
                one.to.clone_into(name);
            }
        }
        record
    }
}

impl Saved {
    /// Notes a rename. The earlier changes of the request get the new name too, because the answer
    /// comes after all of them.
    pub(super) fn rename(&mut self, renamed: Renamed) {
        let Renamed { collection, field, to, .. } = &renamed;
        for added in &mut self.added {
            added.rename(&renamed);
        }
        match field {
            Some(field) => {
                let there = self.defaults.iter_mut().filter(|(name, ..)| name == collection);
                for (name, _) in there.flat_map(|(_, _, record)| record) {
                    if name == field {
                        to.clone_into(name);
                    }
                }
            }
            None => {
                let records = self.records.iter_mut().map(|(name, _)| name);
                let defaults = self.defaults.iter_mut().map(|(name, ..)| name);
                for name in records.chain(defaults).filter(|name| *name == collection) {
                    to.clone_into(name);
                }
            }
        }
        self.renames.all.push(renamed);
    }
}

#[cfg(test)]
mod tests {
    use lobster_core::Value;

    use super::*;

    fn renamed(collection: &str, field: Option<&str>, to: &str) -> Renamed {
        Renamed {
            collection: collection.into(),
            field: field.map(Into::into),
            to: to.into(),
            rules: vec!["the role 'sales'".into()],
            rule_count: 1,
            roles_not_changed: Vec::new(),
            links: 0,
            is_first: true,
        }
    }

    #[test]
    fn only_the_owner_sees_the_names_of_the_rules() {
        let all = vec![renamed("orders", Some("total"), "amount")];
        let renames = Renames { all, has_reused: false, is_first: true };
        let owner = renames.members(true, true);
        assert!(owner.contains("sales") && owner.contains("older_versions"), "{owner}");
        let other = renames.members(true, false);
        assert!(!other.contains("sales") && other.contains(r#""rules_changed":1"#), "{other}");
        assert!(!renames.members(false, true).contains("outside"));
        assert_eq!(Renames::default().members(true, true), "");
        assert!(!owner.contains("roles_not_changed"), "{owner}");

        let broken = vec!["clerk".to_owned()];
        let all = vec![Renamed { roles_not_changed: broken, ..renamed("orders", None, "sales") }];
        let renames = Renames { all, ..Renames::default() };
        for is_dry in [true, false] {
            let owner = renames.members(is_dry, true);
            assert!(owner.contains(r#""roles_not_changed":["clerk"]"#), "{owner}");
            assert!(!renames.members(is_dry, false).contains("clerk"));
        }
    }

    #[test]
    fn an_earlier_record_gets_the_names_of_now() {
        let all = vec![
            renamed("a", Some("x"), "old_x"),
            renamed("a", None, "b"),
            renamed("other", Some("y"), "wrong"),
            renamed("b", Some("y"), "x"),
            renamed("b", Some("old_x"), "y"),
        ];
        let renames = Renames { all, has_reused: true, is_first: false };
        let record = vec![("x".to_owned(), Value::Int(1)), ("y".to_owned(), Value::Int(2))];
        let record = renames.with_new_names("a", record);
        assert_eq!(record, [("y".to_owned(), Value::Int(1)), ("x".to_owned(), Value::Int(2))]);
    }

    #[test]
    fn the_earlier_changes_of_a_request_get_the_new_name() {
        let mut saved = Saved::default();
        saved.records.push(("a".into(), 1));
        saved.records.push(("c".into(), 2));
        saved.defaults.push(("a".into(), 1, vec![("x".into(), Value::Int(1))]));
        saved.rename(renamed("a", Some("x"), "y"));
        saved.rename(renamed("a", None, "b"));
        assert_eq!(saved.records, [("b".to_owned(), 1), ("c".to_owned(), 2)]);
        assert_eq!(saved.defaults, [("b".to_owned(), 1, vec![("y".to_owned(), Value::Int(1))])]);
    }
}
