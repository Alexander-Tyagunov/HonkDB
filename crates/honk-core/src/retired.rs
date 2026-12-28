//! Names that a collection or a field had before a rename, or before somebody removed it.
//!
//! A program outside of the database can still use an old name. If another field got this name, the
//! program would read or write the wrong field without an error. So the file keeps the old names for
//! good, and only the owner can permit a second use.

use honk_store::Feature;
use serde::{Deserialize, Serialize};

use crate::catalog::validate_name;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::history::micros;
use crate::memory::NAME;
use crate::{Catalog, Collection, Result, Timestamp, Writer};

/// The most old names of fields in one collection.
const MAX_IN_COLLECTION: usize = 100;
/// The most old names in a file, of fields and of collections together.
const MAX_IN_FILE: usize = 1000;
/// The last ones of a collection and of a file that only the owner can add, so that no other client can
/// take the last place.
const FOR_OWNER_IN_COLLECTION: usize = 10;
const FOR_OWNER_IN_FILE: usize = 100;

/// An old name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retired {
    /// The old name.
    pub name: String,
    /// The name of the same collection or field today. `None` when it is gone, or when more than one
    /// had the old name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The time when it lost the name.
    #[serde(with = "micros")]
    pub at: Timestamp,
}

const OTHER_NAME: &str = "pick another name. Only the owner can permit this one";

fn not_free(name: &str) -> InputError {
    InputError::new(format!("'{}' is not free: this name was used before", cut(name)))
        .code(ErrorCode::NameRetired)
}

fn check_list(list: &[Retired]) -> std::result::Result<(), InputError> {
    for (i, one) in list.iter().enumerate() {
        validate_name(&one.name)?;
        one.to.as_deref().map_or(Ok(()), validate_name)?;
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

    /// Returns `true` when the lists of old names are there, also when they are empty.
    pub(crate) fn has_old_names(&self) -> bool {
        self.retired.is_some()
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

    /// Says if the memory has or had this name.
    pub(crate) fn is_of_memory(&self, memory: &Collection, name: &str) -> bool {
        let is_now = |old: &Retired| old.to.as_deref() == Some(&memory.name);
        name == memory.name
            || name == NAME
            || self.old_names().iter().any(|old| old.name == name && is_now(old))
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
    /// `to` is `None` for a field that somebody removed: what has the name later is another field.
    /// Returns `true` for the first old name in the file.
    pub(crate) fn retire(
        &mut self,
        collection: Option<usize>,
        old: &str,
        to: Option<&str>,
        is_owner: bool,
    ) -> std::result::Result<bool, InputError> {
        let (is_first, is_removed) = (self.retired.is_none(), to.is_none());
        self.retired.get_or_insert_default();
        for collection in &mut self.collections {
            collection.retired.get_or_insert_default();
        }
        let before = self.count_old_names();
        let list = self.old_names_mut(collection);
        for one in list.iter_mut().filter(|one| one.to.as_deref() == Some(old)) {
            one.to = to.map(str::to_owned);
        }
        // The field or the collection has this old name again, so it is not an old one now. The next
        // rename adds it again.
        list.retain(|one| to != Some(one.name.as_str()) || to != one.to.as_deref());
        let count = self.count_old_names();
        let list = self.old_names_mut(collection);
        let to = to.map(str::to_owned);
        let new = Retired { name: old.to_owned(), to, at: Timestamp::now() };
        // A second use of the name ends here. Two things had it, so from now on it belongs to none.
        if let Some(one) = list.iter_mut().find(|one| one.name == old) {
            *one = Retired { to: None, ..new };
            return Ok(is_first);
        }
        // A rename back takes the place of the name that is in use again. The list does not grow, so this
        // also works when only the owner can add more.
        if count < before {
            list.push(new);
            return Ok(is_first);
        }
        let most = |all: usize, for_owner: usize| if is_owner { all } else { all - for_owner };
        let in_collection = most(MAX_IN_COLLECTION, FOR_OWNER_IN_COLLECTION);
        let in_file = most(MAX_IN_FILE, FOR_OWNER_IN_FILE);
        let full = if collection.is_some() && list.len() >= MAX_IN_COLLECTION {
            format!("a collection keeps at most {MAX_IN_COLLECTION} old names of fields")
        } else if count >= MAX_IN_FILE {
            format!("a database keeps at most {MAX_IN_FILE} old names")
        } else if collection.is_some() && list.len() >= in_collection {
            format!("only the owner can add more than {in_collection} old names to a collection")
        } else if count >= in_file {
            format!("only the owner can add more than {in_file} old names to a database")
        } else {
            list.push(new);
            return Ok(is_first);
        };
        Err(InputError::new(full).code(ErrorCode::TooManyRenames).hint(if is_removed {
            "a computed field that goes away needs a place for its old name. Keep the field: it can \
             get another expression"
        } else {
            "a rename back to an old name of the same field or collection still works"
        }))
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

    /// Refuses the name of a collection that is there, or an old one. `current` is as in
    /// [`Self::check_not_retired`].
    ///
    /// A client that must not see the memory gets the same error for its name and for its old names. The
    /// error does not tell that a memory has it: each other collection can have had such a name.
    pub(crate) fn check_new_collection(&self, name: &str, current: Option<&str>) -> Result<()> {
        if let Some(memory) = self.catalog.secret_memory()
            && self.catalog.is_of_memory(memory, name)
        {
            return Err(not_free(name).hint(OTHER_NAME).into());
        }
        if self.catalog.collections.iter().any(|collection| collection.name == name) {
            let error = format!("collection '{}' exists already", cut(name));
            return Err(InputError::new(error).into());
        }
        self.check_not_retired(None, name, current)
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
        // Without `is_some`, a new field could take the name of one that is gone.
        let is_own = current.is_some() && current == old.to.as_deref();
        if is_own || self.change.reused_names.iter().any(|n| n == name) {
            return Ok(());
        }
        let error = not_free(name);
        Err(if self.is_owner() {
            let past = match &old.to {
                Some(to) => format!("it became '{to}' at {}", old.at),
                None => format!("something had it until {}", old.at),
            };
            error.hint(format!(
                "{past}, and programs can still use the old name. Pick another name, or permit this \
                 one with reuse_names"
            ))
        } else {
            error.hint(OTHER_NAME)
        }
        .into())
    }

    /// Makes older programs refuse the file, because they would lose the lists of old names.
    pub(crate) fn use_changed_schema(&mut self) -> Result<()> {
        if !self.txn.has_feature(Feature::ChangedSchema) {
            self.change.is_first_old_name = true;
        }
        Ok(self.txn.use_feature(Feature::ChangedSchema)?)
    }

    /// Returns `true` when this change adds the first old name to the file, so that older programs
    /// cannot open it any more.
    pub fn is_first_old_name(&self) -> bool {
        self.change.is_first_old_name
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
        let mut retire = |old, to| catalog.retire(Some(0), old, to, false).unwrap();
        assert!(retire("n", Some("m")));
        assert!(!retire("m", Some("k")));
        for _ in 0..200 {
            retire("k", Some("n"));
            retire("n", Some("k"));
        }
        let names = |catalog: &Catalog| -> Vec<(String, Option<String>)> {
            let list = catalog.collections[0].old_names().iter();
            list.map(|one| (one.name.clone(), one.to.clone())).collect()
        };
        let pair = |a: &str, b: Option<&str>| (a.to_owned(), b.map(str::to_owned));
        assert_eq!(names(&catalog), [pair("m", Some("k")), pair("n", Some("k"))]);
        catalog.validate_retired().unwrap();
        // The other lists are there and empty.
        assert_eq!(catalog.collections[1].retired, Some(Vec::new()));
        assert_eq!(catalog.retired, Some(Vec::new()));
        // The names of a field that is gone belong to no other field.
        catalog.retire(Some(0), "k", None, false).unwrap();
        assert_eq!(names(&catalog), [pair("m", None), pair("n", None), pair("k", None)]);
        // A second field had the name, so it belongs to none of the two.
        catalog.retire(Some(0), "k", Some("j"), true).unwrap();
        assert_eq!(names(&catalog), [pair("m", None), pair("n", None), pair("k", None)]);
        catalog.validate_retired().unwrap();
        let text = serde_json::to_string(catalog.collections[0].old_names()).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Retired>>(&text).unwrap().len(), 3);
    }

    #[test]
    fn a_collection_and_a_file_have_a_limit() {
        let mut catalog = catalog();
        for i in 0..MAX_IN_COLLECTION {
            catalog.retire(Some(0), &format!("n{i}"), Some("n"), true).unwrap();
        }
        let refuse = |catalog: &mut Catalog, c, to, is_owner| {
            let error = catalog.clone().retire(c, "more", Some(to), is_owner).unwrap_err();
            assert_eq!(error.code, ErrorCode::TooManyRenames);
        };
        refuse(&mut catalog, Some(0), "n", true);
        // A computed field that goes away has no name to go back to.
        let error = catalog.clone().retire(Some(0), "more", None, true).unwrap_err();
        assert!(error.hint.unwrap().contains("Keep the field"));
        // Back to an old name, and forward again.
        catalog.retire(Some(0), "n", Some("n5"), true).unwrap();
        catalog.retire(Some(0), "n5", Some("n"), true).unwrap();
        for i in MAX_IN_COLLECTION..MAX_IN_FILE - FOR_OWNER_IN_FILE {
            catalog.retire(None, &format!("c{i}"), Some("a"), false).unwrap();
        }
        // The last ones are for the owner. A rename back needs no new place.
        refuse(&mut catalog, None, "a", false);
        refuse(&mut catalog, Some(1), "n", false);
        catalog.retire(None, "a", Some("c200"), false).unwrap();
        catalog.retire(None, "c200", Some("a"), false).unwrap();
        for i in MAX_IN_FILE - FOR_OWNER_IN_FILE..MAX_IN_FILE {
            catalog.retire(None, &format!("c{i}"), Some("a"), true).unwrap();
        }
        refuse(&mut catalog, None, "a", true);
        refuse(&mut catalog, Some(1), "n", true);
        catalog.retire(None, "a", Some("c200"), false).unwrap();
        catalog.retire(None, "c200", Some("a"), false).unwrap();
        assert_eq!(catalog.count_old_names(), MAX_IN_FILE);
        catalog.validate_retired().unwrap();
    }

    #[test]
    fn the_last_places_of_a_collection_are_for_the_owner() {
        let mut catalog = catalog();
        let most = MAX_IN_COLLECTION - FOR_OWNER_IN_COLLECTION;
        for i in 0..most {
            catalog.retire(Some(0), &format!("n{i}"), Some("n"), false).unwrap();
        }
        for to in [Some("n"), None] {
            let error = catalog.clone().retire(Some(0), "more", to, false).unwrap_err();
            assert_eq!(error.code, ErrorCode::TooManyRenames);
            assert!(error.message.contains("only the owner"), "{error}");
        }
        // The other collection has its own places, and a rename back needs none.
        catalog.retire(Some(1), "more", Some("n"), false).unwrap();
        catalog.retire(Some(0), "n", Some("n5"), false).unwrap();
        catalog.retire(Some(0), "n5", Some("n"), false).unwrap();
        for i in most..MAX_IN_COLLECTION {
            catalog.retire(Some(0), &format!("n{i}"), Some("n"), true).unwrap();
        }
        assert!(catalog.clone().retire(Some(0), "more", Some("n"), true).is_err());
        // The owner used the last places, and a rename back still needs none.
        for is_owner in [false, true] {
            catalog.retire(Some(0), "n", Some("n5"), is_owner).unwrap();
            assert_eq!(catalog.collections[0].old_names().len(), MAX_IN_COLLECTION);
            catalog.retire(Some(0), "n5", Some("n"), is_owner).unwrap();
            assert_eq!(catalog.collections[0].old_names().len(), MAX_IN_COLLECTION);
        }
        assert!(catalog.clone().retire(Some(0), "n", Some("other"), false).is_err());
        catalog.validate_retired().unwrap();
    }

    #[test]
    fn a_missing_or_wrong_list_is_damage() {
        let mut good = catalog();
        good.validate_retired().unwrap();
        good.check_retired(false).unwrap();
        assert!(good.check_retired(true).is_err());
        good.retire(None, "c", Some("a"), true).unwrap();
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
            &|c| c.retired.get_or_insert_default()[0].to = Some("id".into()),
        ];
        for (i, change) in broken.iter().enumerate() {
            let mut bad = good.clone();
            change(&mut bad);
            assert!(bad.validate_retired().is_err(), "{i}");
        }
    }
}
