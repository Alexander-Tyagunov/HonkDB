//! What a person must know before the numbers of a plot leave the database.

use crate::{Kind, Shape, cloud, scale};

/// For each file, next to the names of its fields.
pub const NOT_PROTECTED: &str = "Everyone who gets the file can read them, and the rights of \
    LobsterDB do not protect it. A group with only one record shows the value of this record.";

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
