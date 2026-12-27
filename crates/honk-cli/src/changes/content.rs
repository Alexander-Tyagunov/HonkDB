//! Operations of the website content in the list of changes.

use honk_content::Operation;
use honk_core::{ErrorCode, InputError, Result};
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

use super::Author;

/// Reads the parts of one operation.
pub fn read<'de, D, T>(from: D) -> std::result::Result<Operation, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Into<Operation>,
{
    T::deserialize(from).map(T::into)
}

/// Refuses a change of what all visitors see from a client that can only write records. For a client
/// with a role of the database, the operation itself looks at the rights for each collection.
pub fn check_client(operation: &Operation, author: &Author, is_dry: bool) -> Result<()> {
    if author.is_owner || author.sight.access.is_some() || is_dry || !operation.is_for_the_site() {
        return Ok(());
    }
    let hint = "try it with dry_run. To save it, use a token with the role admin, or a role of the \
                database that can write these collections";
    let error = "this changes what visitors see, so it needs a right of its own";
    Err(InputError::new(error).code(ErrorCode::NotAllowed).hint(hint).into())
}

/// The member of the answer with what each operation did, in their order. It starts with a comma.
pub fn member(done: &[Json]) -> String {
    if done.is_empty() {
        return String::new();
    }
    format!(r#","content":{}"#, Json::from(done.to_vec()))
}
