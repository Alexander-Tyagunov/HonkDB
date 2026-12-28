//! The start page of one `honk web-view` with several databases: one sign-in for all of them.
//!
//! It has its own address, and it never shows data of a database. A page of a database without a session
//! sends the browser here, with the hash of a secret of its tab. This page makes a code for a person who is
//! signed in, and sends the browser back to the address from its own list. The process of the database gives
//! the code and the secret to this process over a pipe, and only then makes a session.
//!
//! One lock is around all sign-ins, codes and messages to the databases. So each database hears of a sign-in
//! before its end, and an end reaches all sessions.

pub mod link;
pub mod message;
#[cfg(unix)]
mod page;
#[cfg(unix)]
pub mod ring;
#[cfg(unix)]
mod sign_ins;
#[cfg(all(test, unix))]
mod tests;
#[cfg(unix)]
mod users;

#[cfg(unix)]
pub use page::{Home, Side, Way};
