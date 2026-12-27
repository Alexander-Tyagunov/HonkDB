//! The key ring: the keys of a person for all their databases, on their own computer.
//!
//! One password opens the ring. It never goes to a server. A person joins each database one time with a
//! one-time password from an admin, see [`crate::users::people`], and then a command finds the keys for
//! its address here.
//!
//! - [`keys`] has the two keys of a computer for one database.
//! - [`file`](mod@file) keeps them, each one sealed for itself, so a command opens only what it needs.
//! - [`tries`] counts wrong passwords, for all programs of this computer together.
//! - [`join`] talks to a server: a computer joins, or gets new keys.
//! - [`commands`] is `lobster login`.

#[cfg(unix)]
pub mod commands;
#[cfg(unix)]
pub mod file;
#[cfg(unix)]
pub mod join;
#[cfg(any(unix, test))]
pub mod keys;
#[cfg(all(unix, test))]
mod tests;
#[cfg(unix)]
mod tries;
