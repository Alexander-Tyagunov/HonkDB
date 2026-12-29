//! The saved connections of a person: where a database is, how to get there, and its secrets.
//!
//! The desktop app and the start page of `honk web-view` share the list, so a connection that a person saved in one of
//! them opens in the other one too.
//!
//! [`known`] has the places, [`label`] the names and colors, and [`vault`] the tokens and passwords. No place has a
//! secret. [`cloud`] has the clouds with a sign-in, and [`origin`] the word for the place of a database. [`fields`] makes a place from what a person writes, and [`access`] has the command for a new token.

pub mod access;
pub mod cloud;
pub mod errors;
pub mod fields;
pub mod google;
pub mod keys;
pub mod known;
pub mod label;
pub mod origin;
pub mod place;
pub mod program;
pub mod steps;
pub mod text;
pub mod vault;

#[cfg(test)]
#[path = "../../test_dir.rs"]
mod test_dir;

pub use known::{Known, List};
pub use origin::Origin;
pub use place::{LOCAL, Net, Place, Proxy, Secrets, Ssh, hex};
pub use text::shown;
pub use vault::Vault;
