//! Live views: charts of a database that other people open as a web page.
//!
//! The program that has the database makes finished pages by a clock. Another program sends them, and
//! has no way to the data:
//!
//! 1. The owner looks at a [`Preview`] of a [`Draft`] and publishes it. It is a [`View`] then, in the
//!    file `DB.views` beside the database.
//! 2. The [`Maker`] reads the numbers of each view again and again, and puts each page on the
//!    [`Shelf`]. It takes a page away when the owner stops the view, when its last day is over, and
//!    when the database does not have the same fields any more.
//! 3. `lobster views serve` sends the pages from the shelf.
//!
//! Each number stands for at least [`lobster_plot::LEAST`] records, and a name of a group is on the
//! page only when the owner saw it. So a new record cannot put a text on a page.
//!
//! `lobster serve` and the desktop app use this crate, so both make the same pages.

pub mod files;
mod id;
#[cfg(unix)]
mod list;
#[cfg(unix)]
mod maker;
#[cfg(unix)]
mod reading;
mod settings;
#[cfg(unix)]
mod shelf;
#[cfg(all(test, unix))]
#[path = "../../test_dir.rs"]
mod test_dir;
#[cfg(all(test, unix))]
mod tests;
mod view;
mod website;

pub use id::{Id, hex, is_hex, random};
#[cfg(unix)]
pub use list::Views;
#[cfg(unix)]
pub use maker::{CanPublish, Event, Log, Maker, Options, Running, folder, has_views};
pub use settings::Settings;
#[cfg(unix)]
pub use shelf::{Label, Shelf};
pub use view::{
    Act, Confirmed, Draft, EVERY, Listed, Listing, MAX_VIEWS, Preview, Publish, RECOMMENDED_DAYS,
    State, View, is_hidden,
};
pub use website::origin;
