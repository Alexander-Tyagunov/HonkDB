//! The storage engine of LobsterDB: named, ordered key-value trees in one file.
//!
//! - Each commit is atomic and durable. It writes new pages, syncs, and then
//!   writes one of two meta pages.
//! - There is one writer. Readers use snapshots and never wait for the writer.
//! - Each page has a CRC32C checksum. The engine finds damage and reports it.
//!
//! The file format is in `docs/format.md`.
//!
//! ```no_run
//! # fn main() -> lobster_store::Result<()> {
//! use lobster_store::{Direction, Store};
//!
//! let store = Store::create("shop.lobster")?;
//! let mut txn = store.write()?;
//! txn.put("fruit", b"apple", b"red")?;
//! txn.commit()?;
//!
//! let snapshot = store.read()?;
//! let fruit = snapshot.tree("fruit")?;
//! assert_eq!(fruit.get(b"apple")?.as_deref(), Some(&b"red"[..]));
//! let mut range = fruit.range(b"a", None, Direction::Forward)?;
//! while let Some(entry) = range.next_entry()? {
//!     println!("{:?}", entry.key());
//! }
//! # Ok(())
//! # }
//! ```

mod backup;
mod block;
mod btree;
mod cache;
mod check;
mod compact;
mod crc32c;
mod error;
mod estimate;
mod feature;
mod file;
mod freelist;
mod layout;
mod meta;
mod page;
mod pages;
mod range;
mod rebuild;
mod snapshot;
mod store;
#[cfg(test)]
#[path = "../../test_dir.rs"]
mod test_dir;
mod txn;

pub use check::CheckReport;
pub use error::{Error, Result};
pub use feature::Feature;
pub use file::{Storage, sync_parent};
pub use meta::{check_plain, envelope, read_envelope};
pub use page::{MAX_KEY_LEN, PAGE_SIZE};
pub use pages::Bytes;
pub use range::{Direction, Entry, Range};
pub use store::{Store, Usage};
pub use txn::{ReadTxn, Tree, WriteTxn};
