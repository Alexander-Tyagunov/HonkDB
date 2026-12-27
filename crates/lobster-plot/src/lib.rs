//! Plots for the desktop app and the web app: one place for their rules, so both show the same.
//!
//! 1. [`check()`] says whether a [`Plot`] fits its [`Fields`]. [`suggest`] gives a first plot.
//!    [`controls`] has what a person can select, in the words of both apps.
//! 2. [`first_query`] is `None` for many plots. Groups of dates, a scatter plot and a histogram need its
//!    answer.
//! 3. [`query()`] gives the text to run with at most [`MAX_ROWS`] rows. The database does the sums.
//! 4. [`shape()`] makes the finished series, or an error. It never makes a part of a plot.
//! 5. [`picture()`] gives each mark its place, for a program that paints it. [`svg()`], [`page()`],
//!    [`solid_page`] and [`Table::write_csv`] export what the plot shows.
//!
//! For a plot that other people see, [`counted_query`] and [`shape_of_large_groups`] take the place
//! of 3 and 4. Then no number of a group stands for fewer than [`LEAST`] records. For a page that
//! everybody can open, [`shape_of_known_groups`] also hides each name that the owner did not confirm.
//!
//! [`cloud`] is the 3D view of single records, and [`cloud_page`] exports it.
//!
//! [`Prepared`] is the file with which an app prepares a live frame. The program for frames shows all
//! views with [`view_script`].
//!
//! Names from the data have at most [`MAX_NAME`] characters in all of them, and a file has at most
//! [`MAX_FILE`] bytes. A writer stops there with an error for a person.
//!
//! Run both queries on one snapshot. The crate does not read, write or draw by itself.

mod amount;
mod bins;
mod buckets;
mod check;
pub mod cloud;
mod controls;
mod digits;
mod fields;
mod finished;
mod grid;
mod linked;
pub mod months;
mod name;
mod page;
mod picture;
mod plot;
mod prepared;
mod query;
pub mod scale;
pub mod settings;
mod shape;
mod size;
mod small;
mod solid;
mod svg;
mod table;
mod text;
mod tip;
mod warning;

pub use amount::Amount;
pub use bins::Bins;
pub use buckets::Bucket;
pub use check::{check, suggest};
pub use controls::{Change, Choice, Control, columns, controls, fit};
pub use digits::Seen;
pub use fields::Fields;
pub use grid::{Group, GroupKind, Series};
pub use linked::{LinkNames, link_names, name_field};
pub use name::{MAX_NAME, file_name, short_name};
pub use page::{
    MAX_LIVE_PAGE, embed_code, empty_live_page, live_embed_code, live_page, page, page_policy,
};
pub use picture::{Align, Area, Mark, Paint, Picture, Place, Point, Slice, Spot, picture};
pub use plot::{Bars, Kind, Measure, Order, Plot, Source};
pub use prepared::{Framed, PREPARED_FORMAT, Prepared, REFRESH, prepared_name, publish_command};
pub use query::{columns_query, counted_query, first_query, query};
pub use shape::{Axis, GroupNames, Shape, shape, shape_of_known_groups, shape_of_large_groups};
pub use small::LEAST;
pub use solid::{
    VIEW_STYLE, cloud_data, cloud_embed_code, cloud_page, solid_data, solid_embed_code, solid_page,
    view_script,
};
pub use svg::svg;
pub use table::{Numbers, Table, sort_rows};
pub use text::{Limited, MAX_FILE, MAX_RECORDS_FILE, too_large};
pub use tip::{Tip, TipValue};
pub use warning::{FRAME_OF_POINTS, FRAME_OF_VALUES, NOT_PROTECTED};

use lobster_core::InputError;

/// The most rows of an answer. The web server has the same limit.
pub const MAX_ROWS: usize = 10_000;
/// The most groups along the x axis. More do not fit on a screen.
pub const MAX_GROUPS: usize = 1_200;
/// The most series, with the one for all other groups.
pub const MAX_SERIES: usize = 8;
/// The most slices of a pie, with the one for all other groups.
pub const MAX_SLICES: usize = 6;
/// The most points of a scatter plot.
pub const MAX_POINTS: usize = 5_000;
/// The points of a scatter plot without a limit of its own.
pub const DEFAULT_POINTS: usize = 2_000;

type Result<T> = std::result::Result<T, InputError>;
