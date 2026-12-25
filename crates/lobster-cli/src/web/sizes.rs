//! The most that an import or a new file can send to the database server in one request.
//!
//! These numbers depend on that server, so the web app asks for them before each import and each file.

use lobster_core::MAX_FILE;
use serde_json::Value as Json;

use crate::names::{MAX_LIST, MAX_VALUES};

/// The changes of one import. The server can permit less, see `load_bytes`. All places for files
/// together need half of the memory for answers.
const MOST_CHANGES: usize = 32 << 20;
/// The largest and the smallest request of the servers that exist now.
const LARGE_REQUEST: usize = 4 << 20;
const SMALL_REQUEST: usize = 1 << 20;
/// `/v1/info` does not tell this number. A server with smaller requests also takes fewer values.
const SMALL_VALUES: usize = 120_000;
/// The place for the other parts of a request, in bytes and in values.
const OTHER_BYTES: usize = 64 << 10;
const OTHER_VALUES: usize = 100;

/// The most bytes of a new file in a record, from the answer of `/v1/info`. A missing number counts as the
/// smallest one of the servers that exist now, and they all have [`MAX_FILE`].
pub fn file_bytes(info: &Json) -> usize {
    let most = info["limits"]["file_bytes"].as_u64().and_then(|most| usize::try_from(most).ok());
    most.unwrap_or(MAX_FILE).min(MAX_FILE)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Sizes {
    /// The bytes of the changes in a request to `/v1/write`, and the values in them.
    write: usize,
    values: usize,
    /// The bytes of the changes of the whole import.
    pub load: usize,
}

impl Sizes {
    /// Reads the answer of `/v1/info`. A missing number counts as the smallest one.
    pub fn of(info: &Json) -> Self {
        let read = |name: &str| {
            info["limits"][name].as_u64().map(|most| usize::try_from(most).unwrap_or(usize::MAX))
        };
        let request = read("request_bytes").unwrap_or(SMALL_REQUEST).min(LARGE_REQUEST);
        let values = if request < LARGE_REQUEST { SMALL_VALUES } else { MAX_VALUES };
        let write = request.saturating_sub(OTHER_BYTES);
        // Without the member, the server has no `/v1/load`, and only small imports work.
        // The first line of a load needs a little place.
        let load = read("load_bytes").map_or(write, |most| most.saturating_sub(4 << 10));
        Self { write, values: values - OTHER_VALUES, load: load.min(MOST_CHANGES) }
    }

    /// Says if one request to `/v1/write` can have all these changes.
    pub fn is_one_write(&self, bytes: usize, values: usize, changes: usize) -> bool {
        bytes <= self.write && values <= self.values && changes < MAX_LIST / 2
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// WEB-21
    #[test]
    fn a_file_is_never_larger_than_both_servers_permit() {
        let of = |most: Json| file_bytes(&json!({ "limits": { "file_bytes": most } }));
        assert_eq!((of(json!(1000)), of(json!(0))), (1000, 0));
        for most in [json!(MAX_FILE), json!(MAX_FILE + 1), json!(u64::MAX), Json::Null, json!("1")]
        {
            assert_eq!(of(most.clone()), MAX_FILE, "{most}");
        }
        assert_eq!(file_bytes(&Json::Null), MAX_FILE);
    }

    /// WEB-21
    #[test]
    fn a_server_with_little_memory_gets_smaller_requests() {
        let of = |request: Json, load: Json| {
            Sizes::of(&json!({ "limits": { "request_bytes": request, "load_bytes": load } }))
        };
        let large = of(json!(4 << 20), json!(64 << 20));
        assert!(large.is_one_write(3 << 20, 199_000, 49_000));
        assert!(!large.is_one_write(4 << 20, 1, 1));
        assert!(!large.is_one_write(1, 200_000, 1));
        assert!(!large.is_one_write(1, 1, 50_000));
        assert_eq!(large.load, 32 << 20);

        let small = of(json!(1 << 20), json!(2 << 20));
        assert!(small.is_one_write(900 << 10, 119_000, 49_000));
        assert!(!small.is_one_write(1 << 20, 1, 1));
        assert!(!small.is_one_write(1, 120_000, 1));
        assert_eq!(small.load, (2 << 20) - (4 << 10));

        // Each number below the largest request means fewer values.
        assert!(!of(json!((4 << 20) - 1), json!(2 << 20)).is_one_write(1, 120_000, 1));
        // A later server can permit more, and this app does not use that.
        assert_eq!(of(json!(1_u64 << 40), json!(1_u64 << 40)), large);
        // Without the numbers, the smallest server counts.
        for missing in [Json::Null, json!("1"), json!(-1)] {
            let sizes = of(missing.clone(), missing);
            assert_eq!((sizes.write, sizes.values), (small.write, small.values));
            assert_eq!(sizes.load, small.write);
        }
        assert_eq!(Sizes::of(&Json::Null).load, small.write);
        assert!(!of(json!(0), json!(0)).is_one_write(1, 1, 1));
    }
}
