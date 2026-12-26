//! The fields that a plot can use, with the check that keeps other text out of a query.

use lobster_core::{Catalog, Column, ID, InputError, Type};

use crate::{LinkNames, Result};

/// The longest path. A name in the engine has at most 100 bytes.
const MAX_PATH: usize = 301;
/// The parser reads these as something else at the start of an expression, in all spellings. The
/// engine refuses only the lower case as the name of a field.
const NOT_FIELDS: [&str; 4] = ["true", "false", "null", "not"];
/// The same for the name of a collection.
const NOT_COLLECTIONS: [&str; 2] = ["select", "from"];

/// The columns of a source, and the collections behind their links.
#[derive(Clone, Debug)]
pub struct Fields<'a> {
    catalog: &'a Catalog,
    columns: Vec<Column>,
    names: Option<LinkNames>,
}

impl<'a> Fields<'a> {
    /// The id, the fields and the computed fields of a collection.
    pub fn of_collection(catalog: &'a Catalog, name: &str) -> Result<Self> {
        let collection = catalog.collection(name)?;
        let own = collection.fields.iter();
        let own = own.map(|field| Column { name: field.name.clone(), ty: field.ty.clone() });
        let mut columns = vec![Column { name: ID.to_owned(), ty: Type::Int }];
        columns.extend(own);
        columns.extend(catalog.computed_columns(collection)?);
        Ok(Self { catalog, columns, names: None })
    }

    /// The columns of the result of a query.
    pub fn of_query(catalog: &'a Catalog, columns: Vec<Column>) -> Self {
        Self { catalog, columns, names: None }
    }

    /// Uses these names for linked records, and not the ones that the schema has now.
    pub fn with_names(self, names: LinkNames) -> Self {
        Self { names: Some(names), ..self }
    }

    pub(crate) fn names(&self) -> Option<&LinkNames> {
        self.names.as_ref()
    }

    /// The columns, without the ones behind links.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub(crate) fn catalog(&self) -> &'a Catalog {
        self.catalog
    }

    /// The type of a field, for example `total` or `customer.country`. It follows one link.
    pub fn find(&self, path: &str) -> Result<Type> {
        if path.len() > MAX_PATH {
            return Err(InputError::new("the name of a field is too long"));
        }
        let own = |name: &str| self.columns.iter().find(|column| column.name == name);
        if let Some(column) = own(path) {
            usable(path)?;
            return Ok(column.ty.clone());
        }
        if let Some((link, name)) = path.rsplit_once('.')
            && let Some(Type::Link(target)) = own(link).map(|column| &column.ty)
        {
            usable(path)?;
            if name == ID {
                return Ok(Type::Int);
            }
            let target = self.catalog.collection(target)?;
            return Ok(target.fields[target.field(name)?].ty.clone());
        }
        Err(InputError::unknown("field", path, self.columns.iter().map(|c| c.name.as_str())))
    }

    /// Makes sure that the name of a collection can stand in a query.
    pub(crate) fn check_collection(&self, name: &str) -> Result<()> {
        if name.len() > MAX_PATH {
            return Err(InputError::new("the name of a collection is too long"));
        }
        let found = self.catalog.collection(name)?;
        if !is_word(&found.name) || is_one_of(name, &NOT_COLLECTIONS) {
            return Err(cannot_use(name));
        }
        Ok(())
    }
}

fn usable(path: &str) -> Result<()> {
    let first = path.split('.').next().unwrap_or_default();
    if !path.split('.').all(is_word) || is_one_of(first, &NOT_FIELDS) {
        return Err(cannot_use(path));
    }
    Ok(())
}

fn cannot_use(name: &str) -> InputError {
    InputError::new(format!("a query cannot use the name '{name}'")).hint("give it another name")
}

fn is_one_of(name: &str, words: &[&str]) -> bool {
    words.contains(&name.to_lowercase().as_str())
}

/// The language has no quotes for names, so a name must be one word.
fn is_word(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}
