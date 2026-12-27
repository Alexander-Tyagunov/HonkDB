//! The numbers of a plot from the database server. The web app and the frames use it.

use std::sync::Arc;

use lobster_core::{Catalog, Column, InputError, QueryResult, Stats, Type, Value, Zone};
use lobster_plot::{Fields, GroupNames, LinkNames, Plot, Shape, Source};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::files::{Schema, type_of};

/// Two queries of one plot can see different data when somebody writes between them.
const TRIES: usize = 3;

/// Sends a query for one person or for one frame.
pub trait Ask: Sync {
    type Error: Send;

    fn ask(
        &self,
        query: &str,
        zone: Zone,
    ) -> impl Future<Output = Result<QueryResult, Self::Error>> + Send;

    /// Runs work on the rows of the last answer on a thread for long work. It keeps the place of these
    /// rows until it ends.
    fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> impl Future<Output = Result<T, Self::Error>> + Send;
}

/// Why there are no numbers.
pub enum Failed<E> {
    /// The query had no answer.
    Asked(E),
    /// The settings or the source do not fit the data. The text is for the owner of the data.
    Refused(InputError),
    /// The server answered in another form.
    Broken(anyhow::Error),
}

impl<E> From<InputError> for Failed<E> {
    fn from(error: InputError) -> Self {
        Self::Refused(error)
    }
}

/// Who sees the numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), expect(dead_code, reason = "live frames and `charts` need Unix"))]
pub enum Viewer {
    /// The person whose rights the query has.
    Own,
    /// Other people. They get no number of a small group.
    Others,
    /// Everybody. A group has its name only when the owner confirmed it.
    Everybody(Arc<GroupNames>),
}

/// The data that a plot can use.
pub struct Known {
    catalog: Catalog,
    columns: Vec<Column>,
    /// See [`Known::keep_names`].
    names: Option<LinkNames>,
    pub zone: Zone,
}

impl Known {
    /// What the schema and the source show.
    pub async fn read<A: Ask>(
        ask: &A,
        schema: &Schema,
        source: &Source,
    ) -> Result<Self, Failed<A::Error>> {
        let catalog = schema.catalog().map_err(|error| Failed::Broken(error.into()))?;
        let zone = Zone::find(&schema.zone).map_err(|error| Failed::Broken(error.into()))?;
        let columns = match source {
            Source::Collection(name) => {
                let mut columns = Fields::of_collection(&catalog, name)?.columns().to_vec();
                let own = schema.collections.iter().filter(|part| part.name == *name);
                for field in own.flat_map(|part| &part.computed) {
                    let ty = type_of(&field.ty).map_err(|error| Failed::Broken(error.into()))?;
                    columns.push(Column { name: field.name.clone(), ty });
                }
                columns
            }
            Source::Query(_) => {
                let query = lobster_plot::columns_query(source)?;
                ask.ask(&query, zone).await.map_err(Failed::Asked)?.columns
            }
        };
        Ok(Self { catalog, columns, names: None, zone })
    }

    pub fn fields(&self) -> Fields<'_> {
        let fields = Fields::of_query(&self.catalog, self.columns.clone());
        match &self.names {
            Some(names) => fields.with_names(names.clone()),
            None => fields,
        }
    }

    /// Uses only these names for the linked records of a plot, or without them the ones of today.
    /// Returns the names, for the next time.
    #[cfg(unix)]
    pub fn keep_names(
        &mut self,
        plot: &Plot,
        names: Option<&LinkNames>,
    ) -> Result<LinkNames, InputError> {
        self.names = names.cloned();
        let names = lobster_plot::link_names(plot, &self.fields())?;
        self.names = Some(names.clone());
        Ok(names)
    }

    async fn rows<A: Ask>(&self, ask: &A, query: &str) -> Result<QueryResult, Failed<A::Error>> {
        ask.ask(query, self.zone).await.map_err(Failed::Asked)
    }

    /// The query of a plot and its finished numbers.
    pub async fn shape<A: Ask>(
        self: &Arc<Self>,
        ask: &A,
        plot: &Plot,
        viewer: Viewer,
    ) -> Result<(String, Shape), Failed<A::Error>> {
        let first = lobster_plot::first_query(plot, &self.fields())?;
        let mut before = match &first {
            Some(query) => Some(self.rows(ask, query).await?),
            None => None,
        };
        let mut tries = 1;
        loop {
            let query = match viewer {
                Viewer::Own => lobster_plot::query(plot, &self.fields(), before.as_ref()),
                Viewer::Others | Viewer::Everybody(_) => {
                    lobster_plot::counted_query(plot, &self.fields(), before.as_ref())
                }
            }?;
            let answer = self.rows(ask, &query).await?;
            // The rows go away with this work.
            let (own, data, first_rows) = (plot.clone(), Arc::clone(self), before.clone());
            let viewer = viewer.clone();
            let work = move || {
                let (fields, first) = (data.fields(), first_rows.as_ref());
                match viewer {
                    Viewer::Own => lobster_plot::shape(&own, &fields, first, &answer),
                    Viewer::Others => {
                        lobster_plot::shape_of_large_groups(&own, &fields, first, &answer)
                    }
                    Viewer::Everybody(names) => {
                        lobster_plot::shape_of_known_groups(&own, &fields, first, &answer, &names)
                    }
                }
            };
            let shape = ask.work(work).await.map_err(Failed::Asked)?;
            let (Err(error), Some(first)) = (&shape, &first) else {
                return Ok((query, shape?));
            };
            let after = self.rows(ask, first).await?;
            let is_same = before.as_ref().is_some_and(|before| before.rows == after.rows);
            if is_same || tries == TRIES {
                return Err(error.clone().into());
            }
            tries += 1;
            before = Some(after);
        }
    }
}

/// The body of a request to `/v1/query`.
pub fn body(query: &str, max_rows: usize) -> String {
    json!({ "query": query, "max_rows": max_rows }).to_string()
}

/// An answer of `/v1/query`.
#[derive(Deserialize)]
pub struct Rows {
    columns: Vec<String>,
    types: Vec<String>,
    rows: Vec<Vec<Json>>,
    stats: RowStats,
}

#[derive(Deserialize)]
struct RowStats {
    truncated: bool,
}

impl Rows {
    pub fn result(self, zone: Zone) -> anyhow::Result<QueryResult> {
        anyhow::ensure!(self.columns.len() == self.types.len(), "a column has no type");
        // Without a row, there is no value to read. Then a type that this program does not know is only
        // a column that no plot can use.
        let is_known = |ty: &String| !self.rows.is_empty() || type_of(ty).is_ok();
        let known = self.columns.into_iter().zip(&self.types).filter(|(_, ty)| is_known(ty));
        let columns = known.map(|(name, ty)| Ok(Column { name, ty: type_of(ty)? }));
        let columns: Vec<Column> = columns.collect::<lobster_import::Result<_>>()?;
        let row = |row: &Vec<Json>| -> anyhow::Result<Vec<Value<'static>>> {
            anyhow::ensure!(row.len() == columns.len(), "a row has another number of values");
            // With rows, each type is known, so no column is missing here.
            let cells = row.iter().zip(self.types.iter().zip(&columns));
            cells.map(|(json, (name, own))| cell(json, name, &own.ty, zone)).collect()
        };
        let rows = self.rows.iter().map(row).collect::<anyhow::Result<_>>()?;
        let stats = Stats { truncated: self.stats.truncated, ..Stats::default() };
        Ok(QueryResult { columns, rows, stats, versions: None, source: None })
    }
}

/// The value of a cell. Of a file, a plot can use only the name, so all other members stay out, also
/// one that a later server adds.
fn cell(json: &Json, name: &str, ty: &Type, zone: Zone) -> anyhow::Result<Value<'static>> {
    if name == "file" {
        let name = json.get("name").and_then(Json::as_str);
        return Ok(name.map_or(Value::Null, |name| Value::Str(name.to_owned().into())));
    }
    Ok(Value::from_json(json, ty, zone)?.into_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// A later server sends the hash of the content too.
    #[test]
    fn a_file_in_an_answer_has_only_its_name() {
        let file = |hash: &str| {
            json!({ "name": "scan.pdf", "type": "application/pdf", "size": 7_301,
                "sha256": hash.repeat(32), "added_later": "marker" })
        };
        let answer = json!({
            "columns": ["photo", "n"], "types": ["file", "int"], "stats": { "truncated": false },
            "rows": [[file("ab"), "1"], [file("cd"), "1"], [null, "1"], [{ "size": 1 }, "1"]],
        });
        let rows: Rows = serde_json::from_value(answer).unwrap();
        let rows = rows.result(Zone::UTC).unwrap().rows;
        let names: Vec<_> = rows.iter().map(|row| row[0].clone()).collect();
        let name = || Value::Str("scan.pdf".into());
        // The hash does not tell two files with one name apart.
        assert_eq!(names, [name(), name(), Value::Null, Value::Null]);
        let text = format!("{rows:?}");
        for hidden in ["abab", "cdcd", "marker", "7301", "application"] {
            assert!(!text.contains(hidden), "{hidden}: {text}");
        }
    }
}
