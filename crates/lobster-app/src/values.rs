//! The values for the names with a `$` in a query, and the time zone of the query.
//!
//! They go to the database apart from the text of the query, so a value cannot change what the query does.

use eframe::egui::{CollapsingHeader, FontId, TextEdit, Ui};
use lobster_core::{InputError, Params, QueryOptions, QueryResult, Result, Zone, param_names};
use serde_json::{Map, Value as Json};

use crate::cited::with_codes;
use crate::data::Snapshot;
use crate::grid;
use crate::theme::{note, palette};

const EXAMPLE: &str = r#"{"least": {"type": "decimal", "value": "99.50"}}"#;

/// The values and the zone for one run of a query.
#[derive(Clone, Default)]
pub struct Values {
    params: Map<String, Json>,
    zone: Option<Zone>,
}

impl Values {
    pub fn is_empty(&self) -> bool {
        self.params.is_empty() && self.zone.is_none()
    }

    /// The zone of the query, or the one of the database.
    pub fn zone_in(&self, snapshot: &Snapshot) -> Zone {
        self.zone.unwrap_or_else(|| grid::zone(snapshot))
    }

    /// Without the values that a part of the query does not use, because these would be an error.
    pub fn only_for(&self, part: &str) -> Self {
        let names = param_names(part).unwrap_or_default();
        let used = self.params.iter().filter(|(name, _)| names.contains(*name));
        let params = used.map(|(name, value)| (name.clone(), value.clone())).collect();
        Self { params, zone: self.zone }
    }

    /// For a file. A local time without a zone is in the zone of the query.
    pub fn options(&self, file: &lobster_core::Snapshot) -> Result<QueryOptions> {
        let zone = self.zone.map_or_else(|| file.catalog().zone(), Ok)?;
        let params = Params::from_json(&self.params, zone)?;
        Ok(QueryOptions { params, zone: self.zone, ..QueryOptions::default() })
    }

    /// For a server. `body` is the request for `/v1/query`.
    pub fn add_to(&self, body: &mut Json) {
        if !self.params.is_empty() {
            body["params"] = self.params.clone().into();
        }
        if let Some(zone) = self.zone {
            body["zone"] = zone.name().into();
        }
    }

    pub fn query(&self, snapshot: &Snapshot, query: &str, max_rows: usize) -> Result<QueryResult> {
        match snapshot {
            Snapshot::File(file) => {
                file.query(query, &QueryOptions { max_rows, ..self.options(file)? })
            }
            Snapshot::Cloud(view) => view.query_with(query, max_rows, self),
        }
    }
}

/// What the person writes for them.
#[derive(Default)]
pub struct ValuesInput {
    params: String,
    zone: String,
    /// Opens or closes the inputs in the next frame.
    opens: Option<bool>,
}

impl ValuesInput {
    /// The values of a citation. Its zone is the one of the database.
    pub fn cited(params: Option<String>) -> Self {
        let params = params.unwrap_or_default();
        Self { opens: Some(!params.is_empty()), params, zone: String::new() }
    }

    #[cfg(test)]
    pub fn new(params: &str, zone: &str) -> Self {
        Self { params: params.into(), zone: zone.into(), opens: Some(true) }
    }

    /// Reads both inputs.
    pub fn read(&self) -> Result<Values> {
        let (params, zone) = (self.params.trim(), self.zone.trim());
        let params = match params {
            "" => Map::new(),
            text => serde_json::from_str(text).map_err(|_| {
                InputError::new("The values are not a JSON object.")
                    .hint(format!("for example {EXAMPLE}"))
            })?,
        };
        let zone = (!zone.is_empty()).then(|| Zone::find(zone)).transpose()?;
        Ok(Values { params, zone })
    }

    /// The values with codes, when they have signs that nobody can see.
    pub fn hidden(&self) -> Option<String> {
        with_codes(&self.params)
    }

    /// `query` is the text of the editor. A name in it that needs a value opens the inputs.
    pub fn show(&mut self, ui: &mut Ui, query: &str, has_new_query: bool, snapshot: &Snapshot) {
        let p = palette(ui);
        if has_new_query && query.contains('$') && self.params.trim().is_empty() {
            self.opens = Some(true);
        }
        let head = CollapsingHeader::new(note("Values and time zone", p)).id_salt("query values");
        head.open(self.opens.take()).show(ui, |ui| {
            let label = ui.label(note("Values for the names with a $, as JSON", p));
            let input = TextEdit::multiline(&mut self.params)
                .id_salt("query params")
                .hint_text(EXAMPLE)
                .font(FontId::monospace(13.0))
                .desired_width(f32::INFINITY)
                .desired_rows(2);
            ui.add(input).labelled_by(label.id);
            ui.add_space(4.0);
            let own = grid::zone(snapshot);
            let text = format!("Time zone of this query. Without one, it is {}", own.name());
            let label = ui.label(note(text, p));
            let input = TextEdit::singleline(&mut self.zone)
                .id_salt("query zone")
                .hint_text(own.name())
                .desired_width(260.0);
            ui.add(input).labelled_by(label.id);
        });
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_part_of_a_query_gets_only_its_own_values() {
        let input = ValuesInput::new(r#"{"a": 1, "b": 2}"#, "Asia/Tokyo");
        let values = input.read().unwrap();
        let part = values.only_for("things | where x = $a and y = \"$b\"");
        assert_eq!(part.params.keys().collect::<Vec<_>>(), ["a"]);
        assert_eq!(part.zone, values.zone);
        assert!(!part.is_empty() && ValuesInput::default().read().unwrap().is_empty());
    }

    #[test]
    fn wrong_values_have_an_error() {
        for (params, zone) in [("{", ""), ("[1]", ""), ("1", ""), ("", "Nowhere/Land")] {
            let input = ValuesInput::new(params, zone);
            assert!(input.read().is_err(), "{params} {zone}");
        }
    }
}
