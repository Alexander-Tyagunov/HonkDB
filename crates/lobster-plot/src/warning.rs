//! What a person must know before the numbers of a plot leave the database.

use crate::{Kind, Measure, Plot, Shape, Source, cloud, scale};

/// For each file, next to the names of its fields.
pub const NOT_PROTECTED: &str = "Everyone who gets the file can read them, and the rights of \
    LobsterDB do not protect it. A group with only one record shows the value of this record.";

/// For a live frame with a point for each record.
pub const FRAME_OF_POINTS: &str = "Each point is one record, so readers see single records.";
/// For a live frame with the lowest or the highest value of each group.
pub const FRAME_OF_VALUES: &str =
    "Each lowest or highest value is from one record, so readers see values of single records.";

impl Plot {
    /// Returns `true` when each number is the value of one record, and not of a group.
    pub fn is_of_records(&self) -> bool {
        self.frame_warning().is_some()
    }

    /// Says that a live frame shows single records, or gives `None` for groups of them.
    pub fn frame_warning(&self) -> Option<&'static str> {
        if matches!(self.kind, Kind::Scatter { .. }) {
            return Some(FRAME_OF_POINTS);
        }
        matches!(self.measure, Measure::Min(_) | Measure::Max(_)).then_some(FRAME_OF_VALUES)
    }

    /// Says why this plot cannot be on a page that everybody can open, or gives `None`.
    ///
    /// There, each group must have records and a name that this crate can check.
    pub fn public_error(&self) -> Option<&'static str> {
        if matches!(self.source, Source::Query(_)) {
            return Some("a chart for a page needs a collection, and not a query of its own");
        }
        if self.is_of_records() {
            return Some("a chart for a page cannot show values of single records");
        }
        // Their steps and places come from the values of records.
        let has_numbers = self.kind.is_ordered() && self.bucket.is_none();
        (self.kind == Kind::Histogram || has_numbers)
            .then_some("a chart for a page needs groups of names or of time, and not of numbers")
    }
}

impl Shape {
    /// Says that a file has the values of single records, or gives `None` for groups of them.
    pub fn warning(&self) -> Option<String> {
        if let Kind::Scatter { .. } = self.kind {
            return Some(of_records(self.points.len(), &[&self.x_name, &self.value_name]));
        }
        self.is_of_records.then(|| {
            if self.kind == Kind::Number {
                return format!(
                    "The file contains the exact value of a single record: {}.",
                    self.value_name
                );
            }
            format!(
                "The file contains the values of single records: each number of {} is from one \
                 record.",
                self.value_name
            )
        })
    }
}

impl cloud::Picture {
    /// Says how many single records are in a file, and with which fields.
    pub fn warning(&self) -> String {
        of_records(self.count(), &self.fields())
    }
}

fn of_records(count: usize, fields: &[&str]) -> String {
    let records = if count == 1 { "record" } else { "records" };
    let count = scale::with_separators(&count.to_string());
    format!("The file contains the values of {count} single {records}: {}.", fields.join(", "))
}
