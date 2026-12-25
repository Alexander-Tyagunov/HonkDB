//! New fields of a collection in the answer to a write, and the yes that a role can use them.

use lobster_core::{AddedFields, ErrorCode, InputError, Renamed, Result, RoleChange, Writer};
use serde_json::{Value as Json, json};

/// The new fields of one change.
pub struct Added {
    /// The position of the change.
    pub change: usize,
    pub fields: AddedFields,
    /// The client knows that a role can use the fields.
    pub has_yes: bool,
    /// The names of the roles that can read and write the collection at the end of the request.
    readers: Vec<String>,
    writers: Vec<String>,
}

impl Added {
    pub fn new(change: usize, fields: AddedFields, has_yes: bool) -> Self {
        Self { change, fields, has_yes, readers: Vec::new(), writers: Vec::new() }
    }

    /// Uses the new names of a later change in the same request.
    pub fn rename(&mut self, renamed: &Renamed) {
        let Renamed { collection, field, to, .. } = renamed;
        let is_there = self.fields.collection == *collection;
        let set = |name: &mut String, old: &str| {
            if name == old {
                to.clone_into(name);
            }
        };
        let Some(field) = field else {
            set(&mut self.fields.collection, collection);
            for link in &mut self.fields.second_links {
                set(&mut link.collection, collection);
                set(&mut link.target, collection);
                if let Some(rest) = link.instead.strip_prefix(&format!("has({collection}.")) {
                    link.instead = format!("has({to}.{rest}");
                }
            }
            return;
        };
        if !is_there {
            return;
        }
        for (name, _) in &mut self.fields.fields {
            set(name, field);
        }
        for link in &mut self.fields.second_links {
            set(&mut link.field, field);
            if link.instead == format!("has({collection}.{field})") {
                link.instead = format!("has({collection}.{to})");
            }
        }
    }

    /// Looks for the roles that can use the new fields. A request can also set the roles, so this
    /// comes after all its changes.
    pub fn find_roles(&mut self, writer: &Writer<'_>) -> Result<()> {
        (self.readers, self.writers) = writer.catalog().roles_of(&self.fields.collection)?;
        Ok(())
    }

    /// Refuses to save the fields when a role can use them and the client did not say yes to it. The
    /// same is true for `changed`, the roles that work again with the new names of the request. Only
    /// the owner sees the names of the roles.
    pub fn check_yes(&self, is_owner: bool, changed: &[RoleChange]) -> Result<()> {
        if self.has_yes {
            return Ok(());
        }
        if is_owner && !changed.is_empty() {
            let changed: Vec<_> = changed.iter().map(RoleChange::to_string).collect();
            let error = format!("with this request, {}", changed.join("; "));
            return Err(InputError::new(error)
                .code(ErrorCode::RolesCanUse)
                .hint(
                    "nothing was saved. Send roles_can_use when the clients of these roles must have \
                     their rights back. Otherwise correct or remove the roles first",
                )
                .into());
        }
        if self.readers.is_empty() {
            return Ok(());
        }
        let collection = &self.fields.collection;
        let who = match self.readers.as_slice() {
            [role] if is_owner => format!("the role '{role}'"),
            roles if is_owner => format!("the roles {}", roles.join(", ")),
            _ => "a role".to_owned(),
        };
        let error = format!("{who} can use {collection}, and thus also each new field of it");
        Err(InputError::new(error)
            .code(ErrorCode::RolesCanUse)
            .hint(
                "nothing was saved. A dry run shows who can read and write the field. The owner of \
                 the database decides if a role can use it. Values that a role must not see need \
                 their own collection",
            )
            .into())
    }

    fn json(&self, is_dry: bool, is_owner: bool) -> impl Iterator<Item = Json> {
        let roles = move |names: &[String]| {
            if is_owner { json!(names) } else { json!(!names.is_empty()) }
        };
        self.fields.fields.iter().map(move |(field, filled)| {
            let collection = &self.fields.collection;
            let mut line = json!({"collection": collection, "field": field, "filled": filled});
            if is_dry {
                line["visible_to_roles"] = roles(&self.readers);
                line["writable_by_roles"] = roles(&self.writers);
            }
            line
        })
    }
}

/// The members of the answer about new fields, each with a comma at its end.
pub fn members(all: &[Added], is_dry: bool, is_owner: bool) -> String {
    if all.is_empty() {
        return String::new();
    }
    let fields: Json = all.iter().flat_map(|added| added.json(is_dry, is_owner)).collect();
    let mut members = format!(r#""added_fields":{fields},"#);
    let links = all.iter().flat_map(|added| &added.fields.second_links);
    let links: Vec<Json> = links
        .map(|link| {
            json!({
                "collection": link.collection, "field": link.field, "target": link.target,
                "use": link.instead,
            })
        })
        .collect();
    if !links.is_empty() {
        members.push_str(&format!(r#""second_links":{},"#, Json::from(links)));
    }
    members
}
