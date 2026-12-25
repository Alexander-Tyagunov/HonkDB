//! Names that a collection or a field had before a rename.
//!
//! A program outside of the database can still use an old name. If another field got this name, the
//! program would read or write the wrong field without an error. So the file keeps the old names for
//! good, and only the owner can permit a second use.

use lobster_store::Feature;
use serde::{Deserialize, Serialize};

use crate::catalog::validate_name;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::history::micros;
use crate::{Catalog, Collection, Result, Timestamp, Writer};

/// The most old names of fields in one collection.
const MAX_IN_COLLECTION: usize = 100;
/// The most old names in a file, of fields and of collections together.
const MAX_IN_FILE: usize = 1000;

/// An old name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retired {
    /// The old name.
    pub name: String,
    /// The name of the same collection or field today.
    pub to: String,
    /// The time of the rename.
    #[serde(with = "micros")]
    pub at: Timestamp,
}

fn check_list(list: &[Retired]) -> std::result::Result<(), InputError> {
    for (i, one) in list.iter().enumerate() {
        validate_name(&one.name)?;
        validate_name(&one.to)?;
        if list[..i].iter().any(|other| other.name == one.name) {
            return Err(InputError::new(format!("the old name '{}' is there twice", one.name)));
        }
    }
    Ok(())
}

impl Collection {
    /// The old names of its fields. Only the owner may see them.
    pub fn old_names(&self) -> &[Retired] {
        self.retired.as_deref().unwrap_or_default()
    }
}

impl Catalog {
    /// The old names of the collections. Only the owner may see them.
    pub fn old_names(&self) -> &[Retired] {
        self.retired.as_deref().unwrap_or_default()
    }

    /// Fails when the lists of old names are missing in a file with [`Feature::ChangedSchema`], or are
    /// there in another file.
    pub(crate) fn check_retired(&self, has_feature: bool) -> Result<()> {
        if self.retired.is_some() == has_feature { Ok(()) } else { Err(damaged_schema()) }
    }

    /// Checks the lists in a catalog that comes from a file.
    pub(crate) fn validate_retired(&self) -> std::result::Result<(), InputError> {
        for collection in &self.collections {
            if collection.retired.is_some() != self.retired.is_some() {
                return Err(InputError::new("a list of old names is missing"));
            }
            if collection.old_names().len() > MAX_IN_COLLECTION {
                return Err(InputError::new("a collection has too many old names"));
            }
            check_list(collection.old_names())?;
        }
        if self.count_old_names() > MAX_IN_FILE {
            return Err(InputError::new("the file has too many old names"));
        }
        check_list(self.old_names())
    }

    fn count_old_names(&self) -> usize {
        let of_fields = self.collections.iter().map(|c| c.old_names().len());
        self.old_names().len() + of_fields.sum::<usize>()
    }

    fn old_names_mut(&mut self, collection: Option<usize>) -> &mut Vec<Retired> {
        let list = match collection {
            Some(c) => &mut self.collections[c].retired,
            None => &mut self.retired,
        };
        list.get_or_insert_default()
    }

    /// Notes that `old` is now `to`: a field of the collection at this position, or a collection.
    /// Returns `true` for the first rename in the file.
    pub(crate) fn retire(
        &mut self,
        collection: Option<usize>,
        old: &str,
        to: &str,
    ) -> std::result::Result<bool, InputError> {
        let is_first = self.retired.is_none();
        self.retired.get_or_insert_default();
        for collection in &mut self.collections {
            collection.retired.get_or_insert_default();
        }
        let list = self.old_names_mut(collection);
        for one in list.iter_mut().filter(|one| one.to == old) {
            to.clone_into(&mut one.to);
        }
        // The field or the collection has this old name again, so it is not an old one now. The next
        // rename adds it again.
        list.retain(|one| one.name != to || one.to != to);
        let count = self.count_old_names();
        let list = self.old_names_mut(collection);
        let new = Retired { name: old.to_owned(), to: to.to_owned(), at: Timestamp::now() };
        // A second use of the name ends here.
        if let Some(one) = list.iter_mut().find(|one| one.name == old) {
            *one = new;
            return Ok(is_first);
        }
        let full = if collection.is_some() && list.len() >= MAX_IN_COLLECTION {
            format!("a collection keeps at most {MAX_IN_COLLECTION} old names of fields")
        } else if count >= MAX_IN_FILE {
            format!("a database keeps at most {MAX_IN_FILE} old names")
        } else {
            list.push(new);
            return Ok(is_first);
        };
        Err(InputError::new(full)
            .code(ErrorCode::TooManyRenames)
            .hint("a rename back to an old name of the same field or collection still works"))
    }
}

impl Writer<'_> {
    /// Permits these old names for a rename, a new field or a new collection. The list is for this
    /// change until the next call, which replaces it. Only the owner can do this, because a program
    /// can still use the old name for something else.
    pub fn reuse_names(&mut self, names: &[String]) -> Result<()> {
        if !names.is_empty() {
            self.refuse_role("use an old name again")?;
            if !self.is_owner() {
                return Err(InputError::new("only the owner can use an old name again")
                    .code(ErrorCode::OwnerOnly)
                    .hint("leave reuse_names out and pick another name")
                    .into());
            }
        }
        self.change.reused_names = names.to_vec();
        Ok(())
    }

    /// Refuses an old name of a collection, or of a field in the collection at this position.
    /// `current` is the name of what gets the name: it can have its own old name again.
    pub(crate) fn check_not_retired(
        &self,
        collection: Option<usize>,
        name: &str,
        current: Option<&str>,
    ) -> Result<()> {
        let list = match collection {
            Some(c) => self.catalog.collections[c].old_names(),
            None => self.catalog.old_names(),
        };
        let Some(old) = list.iter().find(|old| old.name == name) else { return Ok(()) };
        if current == Some(old.to.as_str()) || self.change.reused_names.iter().any(|n| n == name) {
            return Ok(());
        }
        let error = InputError::new(format!("'{name}' is not free: this name was used before"))
            .code(ErrorCode::NameRetired);
        Err(if self.is_owner() {
            error.hint(format!(
                "it became '{}' at {}, and programs can still use the old name. Pick another name, \
                 or permit this one with reuse_names",
                old.to, old.at
            ))
        } else {
            error.hint("pick another name. Only the owner can permit this one")
        }
        .into())
    }

    /// Makes older programs refuse the file, because they would lose the lists of old names.
    pub(crate) fn use_changed_schema(&mut self) -> Result<()> {
        Ok(self.txn.use_feature(Feature::ChangedSchema)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, Type};

    fn catalog() -> Catalog {
        let mut catalog = Catalog::default();
        for name in ["a", "b"] {
            catalog.add(name, vec![Field::new("n", Type::Int)]).unwrap();
        }
        catalog
    }

    #[test]
    fn the_entries_follow_the_field_and_never_repeat() {
        let mut catalog = catalog();
        assert!(catalog.retire(Some(0), "n", "m").unwrap());
        assert!(!catalog.retire(Some(0), "m", "k").unwrap());
        let names = |catalog: &Catalog| -> Vec<(String, String)> {
            let list = catalog.collections[0].old_names().iter();
            list.map(|one| (one.name.clone(), one.to.clone())).collect()
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(names(&catalog), [pair("n", "k"), pair("m", "k")]);
        for _ in 0..200 {
            catalog.retire(Some(0), "k", "n").unwrap();
            catalog.retire(Some(0), "n", "k").unwrap();
        }
        assert_eq!(names(&catalog), [pair("m", "k"), pair("n", "k")]);
        catalog.validate_retired().unwrap();
        // The other lists are there and empty.
        assert_eq!(catalog.collections[1].retired, Some(Vec::new()));
        assert_eq!(catalog.retired, Some(Vec::new()));
    }

    #[test]
    fn a_collection_and_a_file_have_a_limit() {
        let mut catalog = catalog();
        for i in 0..MAX_IN_COLLECTION {
            catalog.retire(Some(0), &format!("n{i}"), "n").unwrap();
        }
        let code = |result: std::result::Result<bool, InputError>| result.unwrap_err().code;
        assert_eq!(code(catalog.retire(Some(0), "more", "n")), ErrorCode::TooManyRenames);
        // Back to an old name, and forward again.
        catalog.retire(Some(0), "n", "n5").unwrap();
        catalog.retire(Some(0), "n5", "n").unwrap();
        for i in MAX_IN_COLLECTION..MAX_IN_FILE {
            catalog.retire(None, &format!("c{i}"), "a").unwrap();
        }
        assert_eq!(code(catalog.retire(None, "more", "a")), ErrorCode::TooManyRenames);
        assert_eq!(code(catalog.retire(Some(1), "more", "n")), ErrorCode::TooManyRenames);
        catalog.validate_retired().unwrap();
    }

    #[test]
    fn a_missing_or_wrong_list_is_damage() {
        let mut good = catalog();
        good.validate_retired().unwrap();
        good.check_retired(false).unwrap();
        assert!(good.check_retired(true).is_err());
        good.retire(None, "c", "a").unwrap();
        good.check_retired(true).unwrap();
        assert!(good.check_retired(false).is_err());
        let broken: [&dyn Fn(&mut Catalog); 5] = [
            &|c| c.retired = None,
            &|c| c.collections[1].retired = None,
            &|c| {
                let again = c.old_names()[0].clone();
                c.retired.get_or_insert_default().push(again);
            },
            &|c| c.retired.get_or_insert_default()[0].name = "a b".into(),
            &|c| c.retired.get_or_insert_default()[0].to = "id".into(),
        ];
        for (i, change) in broken.iter().enumerate() {
            let mut bad = good.clone();
            change(&mut bad);
            assert!(bad.validate_retired().is_err(), "{i}");
        }
    }
}
