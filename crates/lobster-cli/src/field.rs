//! The commands `field` and `collection`, and the questions before a new field or a new name.

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lobster_core::{Catalog, Database, Field, RoleChange, Type};
use serde_json::{Value as Json, json};

use crate::remote::RemoteArgs;
use crate::target::Target;
use crate::term;
use crate::values::Form;

/// The commands of `lobster field`.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Add a field to a collection that exists
    ///
    /// The records that are there get null, or the value of --fill. A default is only for new
    /// records. Nobody can choose the place of the field: it is the last one.
    Add(Add),
    /// Give a field another name
    ///
    /// The records and the saved rules keep their meaning. Programs, import recipes and frames
    /// outside the database keep the old name.
    Rename(RenameField),
}

/// The commands of `lobster collection`.
#[derive(clap::Subcommand)]
pub enum CollectionCommand {
    /// Give a collection another name
    ///
    /// The links and the saved rules keep their meaning. Programs, import recipes and frames
    /// outside the database keep the old name.
    Rename(RenameCollection),
}

#[derive(clap::Args)]
pub struct RenameField {
    db: PathBuf,
    collection: String,
    field: String,
    /// The new name
    to: String,
    #[command(flatten)]
    options: RenameOptions,
    #[command(flatten)]
    remote: RemoteArgs,
}

#[derive(clap::Args)]
pub struct RenameCollection {
    db: PathBuf,
    collection: String,
    /// The new name
    to: String,
    #[command(flatten)]
    options: RenameOptions,
    #[command(flatten)]
    remote: RemoteArgs,
}

#[derive(Default, clap::Args)]
pub struct RenameOptions {
    /// Permit a new name that was used before. A program with the old name can get wrong data
    #[arg(long)]
    reuse_name: bool,
    /// Do not ask. It is for scripts
    #[arg(long)]
    yes: bool,
}

#[derive(clap::Args)]
pub struct Add {
    db: PathBuf,
    collection: String,
    name: String,
    /// For example string, int, 'money EUR', date, 'link customers' or 'choice [new, paid]'
    #[arg(value_name = "TYPE")]
    ty: Type,
    /// Give this value to all records that are there. The command tries it first
    #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
    fill: Option<String>,
    /// The value of a new record without this field
    #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
    default: Option<String>,
    /// Refuse a record without a value
    #[arg(long)]
    required: bool,
    /// Refuse a value that another record has
    #[arg(long)]
    unique: bool,
    /// Add an index
    #[arg(long)]
    indexed: bool,
    /// Do not ask when a role can use the collection, or works again with the new field. It is for
    /// scripts
    #[arg(long)]
    roles_can_use: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl Command {
    pub fn db(&self) -> &Path {
        match self {
            Self::Add(args) => &args.db,
            Self::Rename(args) => &args.db,
        }
    }

    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Add(add) => add.run(&mut Target::open(&add.db, &add.remote, open)?),
            Self::Rename(RenameField { db, collection, field, to, options, remote }) => {
                let change = json!({
                    "op": "rename_field", "collection": collection, "field": field, "to": to,
                });
                options.run(&mut Target::open(&db, &remote, open)?, change, &to, "--yes")
            }
        }
    }
}

impl CollectionCommand {
    pub fn db(&self) -> &Path {
        let Self::Rename(args) = self;
        &args.db
    }

    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        let Self::Rename(RenameCollection { db, collection, to, options, remote }) = self;
        let change = json!({ "op": "rename_collection", "collection": collection, "to": to });
        options.run(&mut Target::open(&db, &remote, open)?, change, &to, "--yes")
    }
}

impl RenameOptions {
    /// Tries the rename, shows what it means, and asks before it is saved. A script needs `option`.
    pub fn run(&self, target: &mut Target, mut change: Json, to: &str, option: &str) -> Result<()> {
        if self.reuse_name {
            change["reuse_names"] = json!([to]);
        }
        let tried = target.send(&change, true, Form::EXACT)?;
        let renamed = &tried["renamed"][0];
        for rule in renamed["rules"].as_array().into_iter().flatten() {
            let rule = rule.as_str().unwrap_or_default();
            term::line(format_args!("gets the new name: {}", term::one_line(rule)))?;
        }
        for role in renamed["roles_not_changed"].as_array().into_iter().flatten() {
            let role = term::one_line(role.as_str().unwrap_or_default());
            term::line(format_args!(
                "not changed: the role '{role}'. Its rule does not work, so correct it with \
                 lobster role"
            ))?;
        }
        for role in tried["roles_changed"].as_array().into_iter().flatten() {
            let role = term::one_line(role.as_str().unwrap_or_default());
            term::line(format_args!(
                "works again with the new name: the role '{role}'. Its clients get their rights back"
            ))?;
        }
        let links = renamed["links_changed"].as_u64().unwrap_or_default();
        if links > 0 {
            term::line(format_args!("link fields that get the new name: {links}"))?;
        }
        let notes = ["outside", "older_versions", "reuse_risk"];
        let notes = notes.iter().filter_map(|name| tried[*name].as_str());
        let notes: Vec<_> = notes.map(|note| format!("note: {note}")).collect();
        if !agree_to_lines(&notes, self.yes, "Rename?", option)? {
            bail!("nothing was changed");
        }
        target.send(&change, false, Form::EXACT)?;
        term::line(format_args!("the new name is {to}"))?;
        Ok(())
    }
}

impl Add {
    fn run(&self, target: &mut Target) -> Result<()> {
        // Nobody else can change a file that is open here.
        let (is_agreed, is_asked) = match target {
            Target::File(db) => (self.agree(db.read()?.catalog())?, true),
            #[cfg(unix)]
            Target::Remote(_) => {
                let tried = self.send(target, true, false)?;
                let is_agreed = agree_to_answer(&tried, self.roles_can_use, "--roles-can-use")?;
                (is_agreed, self.roles_can_use || has_question(&tried))
            }
        };
        if !is_agreed {
            bail!("nothing was changed");
        }
        if self.fill.is_some() {
            let answer = self.send(target, true, is_asked)?;
            let count = &answer["added_fields"][0]["filled"];
            let (collection, name) = (&self.collection, &self.name);
            term::line(format_args!("{count} records of {collection} get a value in {name}"))?;
        }
        let answer = self.send(target, false, is_asked)?;
        term::line(format_args!("added the field {} to {}", self.name, self.collection))?;
        note_links(&answer, &self.collection)
    }

    fn agree(&self, catalog: &Catalog) -> Result<bool> {
        // A wrong name is an error before the first question.
        catalog.collection(&self.collection)?;
        let field = Field::new(self.name.as_str(), self.ty.clone());
        let after = catalog.with_fields(&self.collection, &[field]);
        Ok(agree_to_roles(&catalog.roles_changed(&after), self.roles_can_use)?
            && (self.roles_can_use || agree(catalog, &self.collection)?))
    }

    fn send(&self, target: &mut Target, is_dry: bool, roles_can_use: bool) -> Result<Json> {
        let mut field = json!({
            "name": self.name, "type": self.ty.to_string(), "required": self.required,
            "unique": self.unique, "indexed": self.indexed,
        });
        if let Some(default) = &self.default {
            field["default"] = self.value(default)?;
        }
        let mut change = json!({
            "op": "add_fields", "collection": self.collection, "fields": [field],
            "roles_can_use": roles_can_use,
        });
        if let Some(fill) = &self.fill {
            change["fill"] = json!({ self.name.as_str(): self.value(fill)? });
        }
        target.send(&change, is_dry, Form::EXACT)
    }

    /// Reads a value of the command line. Only a number and a bool are not a text in JSON.
    fn value(&self, text: &str) -> Result<Json> {
        match self.ty {
            Type::Int | Type::Float | Type::Bool | Type::Link(_) => serde_json::from_str(text)
                .with_context(|| format!("'{}' is not a {}", term::one_line(text), self.ty)),
            _ => Ok(text.into()),
        }
    }
}

/// Says which queries must select a link after a change of `collection`.
pub fn note_links(answer: &Json, collection: &str) -> Result<()> {
    for link in answer["second_links"].as_array().into_iter().flatten() {
        let (target, instead) = (&link["target"], &link["use"]);
        term::line(format_args!(
            "note: two fields of {collection} link to {} now. A query with has({0}) must select one: {}",
            target.as_str().unwrap_or_default(),
            instead.as_str().unwrap_or_default(),
        ))?;
    }
    Ok(())
}

/// The same questions as for a file, from the answer to a dry run of `add_fields`. Only an admin gets the
/// names of the roles.
pub fn agree_to_answer(tried: &Json, has_yes: bool, option: &str) -> Result<bool> {
    agree_to_lines(&role_lines(tried), has_yes, "Continue?", option)
}

/// The real request may say `roles_can_use` only after a question. Another person can make a role after the
/// dry run, and then the server must refuse the change.
pub fn has_question(tried: &Json) -> bool {
    !role_lines(tried).is_empty()
}

fn role_lines(tried: &Json) -> Vec<String> {
    let names = |roles: &Json| -> Option<String> {
        match roles {
            Json::Bool(true) => Some("yes, but only an admin sees their names".into()),
            Json::Array(names) if !names.is_empty() => {
                let names: Vec<_> = names.iter().filter_map(Json::as_str).collect();
                Some(term::one_line(&names.join(", ")))
            }
            _ => None,
        }
    };
    let mut lines = Vec::new();
    if let Some(roles) = names(&tried["roles_changed"]) {
        lines.push(format!("Roles that can show something else, or work again: {roles}."));
    }
    for added in tried["added_fields"].as_array().into_iter().flatten() {
        let Some(readers) = names(&added["visible_to_roles"]) else { continue };
        let writers = names(&added["writable_by_roles"]).unwrap_or_else(|| "nobody".into());
        let field = |name: &str| term::one_line(added[name].as_str().unwrap_or_default());
        lines.push(format!(
            "Roles that can read the new field {} of {}: {readers}. Roles that can write it: {writers}.",
            field("field"),
            field("collection"),
        ));
    }
    lines
}

/// Asks if the roles that can use the collection can also use its new fields. Returns `true` when
/// there is no such role.
pub fn agree(catalog: &Catalog, collection: &str) -> Result<bool> {
    let (readers, writers) = catalog.roles_of(collection)?;
    if readers.is_empty() {
        return Ok(true);
    }
    let writers = if writers.is_empty() { "nobody".to_owned() } else { writers.join(", ") };
    let text = format!(
        "These roles can read each new field of {collection}: {}. These can write it: {writers}.",
        readers.join(", ")
    );
    ask(&text, "Continue?", "--roles-can-use")
}

/// Names the roles that work again with the new names, and asks if their clients can have their rights
/// back. A script says yes with an option, and then the names are still in the output. Returns `true`
/// when there is no such role.
pub fn agree_to_roles(changed: &[RoleChange], has_yes: bool) -> Result<bool> {
    // The database refuses a change after which a role stops working.
    let lines = changed.iter().filter(|role| role.works);
    let lines: Vec<_> = lines.map(|role| format!("with this change, {role}")).collect();
    agree_to_lines(&lines, has_yes, "Continue?", "--roles-can-use")
}

/// Prints each text on a line of its own, and then asks. There is no question without a text, or when
/// the person said yes with the option.
pub fn agree_to_lines(
    lines: &[String],
    has_yes: bool,
    question: &str,
    option: &str,
) -> Result<bool> {
    let Some((last, others)) = lines.split_last() else { return Ok(true) };
    for line in others {
        term::line(format_args!("{line}"))?;
    }
    if has_yes {
        term::line(format_args!("{last}"))?;
        return Ok(true);
    }
    ask(last, question, option)
}

/// Asks a question. The answer is no without a clear yes. A script cannot answer, so it needs the
/// option.
pub fn ask(text: &str, question: &str, option: &str) -> Result<bool> {
    term::line(format_args!("{text}"))?;
    if !io::stdin().is_terminal() {
        bail!("nobody can answer the question here: read the text above, then use {option}");
    }
    let mut out = term::out();
    write!(out, "{question} [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without a question, the real request must not say yes: a role can be new since the dry run.
    #[test]
    fn only_a_question_gives_a_yes() {
        let tried = |readers: Json, changed: Json| {
            json!({ "added_fields": [{ "field": "a", "collection": "b", "visible_to_roles": readers }],
                    "roles_changed": changed })
        };
        for none in [json!({}), tried(json!([]), json!([])), tried(json!(false), json!(null))] {
            assert!(!has_question(&none), "{none}");
        }
        for some in [
            tried(json!(["clerk"]), json!([])),
            tried(json!(true), json!(null)),
            tried(json!([]), json!(["clerk"])),
        ] {
            assert!(has_question(&some), "{some}");
        }
    }
}
