//! From the settings of a frame to what its page draws. An answer has only what the picture shows.

use std::sync::Arc;

use anyhow::anyhow;
use lobster_core::{ErrorCode, InputError, Type, Value, Zone};
use lobster_plot::cloud::{self, Data, Picture};
use lobster_plot::{
    Kind, LinkNames, MAX_FILE, Measure, Numbers, Seen, Shape, Source, cloud_data, short_name,
    solid_data,
};
use serde_json::json;

use super::clock::Moment;
use super::kept::Kept;
use super::prepared::{Shows, check_axes, layout};
use super::reader::{Reader, Told};
use super::trouble::{Costly, Trouble};
use crate::web::builds;
use crate::web::files::Schema;
use crate::web::plot_data::{Ask, Failed, Known, Viewer};
use crate::web::plot_form as form;

/// The first rows for the owner, before a frame is published.
const SAMPLE: usize = 10;
/// The most single records of a view. `lobster serve` has the same limit for an answer.
const MOST_RECORDS: usize = 100_000;
/// The bytes of an answer without its data: a title of 120 characters, a note and the names.
const AROUND: usize = 2 << 10;
const SMALL_GROUPS: &str = "Groups with fewer than 5 records are not here, or they are in Other.";

/// What a reading must give.
pub struct Wanted<'a> {
    pub title: &'a str,
    pub shows: &'a Shows,
    /// From the published frame. A new one has none, and gets it from the reading.
    pub kept: Option<&'a Kept>,
    pub is_rounded: bool,
    pub viewer: Viewer,
}

/// The numbers of a frame, ready for other people.
pub enum Finished {
    Plot { shape: Box<Shape>, has_blocks: bool },
    Records { picture: Box<Picture>, sample: Vec<String> },
}

fn refused(error: impl Into<anyhow::Error>) -> Trouble {
    Trouble::Refused(error.into())
}

/// The numbers were there, but their picture has no place.
fn too_large(error: &InputError) -> Trouble {
    Trouble::Refused(Costly(error.to_string()).into())
}

/// A view of single records must have all of them.
pub(super) fn check_all(is_truncated: bool) -> Result<(), InputError> {
    if !is_truncated {
        return Ok(());
    }
    let text =
        format!("there are more than {MOST_RECORDS} records. A frame never shows a part of them");
    Err(InputError::new(text).code(ErrorCode::QueryTooLarge))
}

fn trouble(failed: Failed<Trouble>) -> Trouble {
    match failed {
        Failed::Asked(trouble) => trouble,
        Failed::Refused(error) => Trouble::of_input(error),
        Failed::Broken(error) => Trouble::Refused(error),
    }
}

impl Finished {
    /// Reads the data between two equal looks at the schema. `told` is the first one, from directly
    /// before. The moment is the start of the second look, so the rights of the token were good then.
    pub async fn read(
        reader: &Reader,
        told: &Told,
        wanted: &Wanted<'_>,
    ) -> Result<(Self, Kept, Moment), Trouble> {
        let Wanted { shows, kept, .. } = *wanted;
        let names = kept.map(|kept| &kept.names);
        let mut own = match kept {
            Some(kept) => {
                kept.check(shows, told).map_err(Trouble::Refused)?;
                kept.clone()
            }
            None => Kept::new(shows, told).map_err(Trouble::Refused)?,
        };
        let source = own.source(shows, told).map_err(Trouble::Refused)?;
        let numbers = Self::numbers(reader, &told.schema, wanted, (names, source));
        let (finished, names) = numbers.await?;
        own.names = names;

        // The rows are gone, so nothing needs their place during this request.
        reader.pause();
        let checked = reader.now();
        let after = reader.rights().await?;
        own.check(shows, &after).map_err(Trouble::Refused)?;
        if after.version != told.version || after.rights != told.rights {
            return Err(Trouble::Later(anyhow!("the structure of the database changed just now")));
        }
        Ok((finished, own, checked))
    }

    /// `kept` takes the place of the collection or of the query text of the frame, see
    /// [`Kept::source`].
    async fn numbers(
        reader: &Reader,
        schema: &Schema,
        wanted: &Wanted<'_>,
        (names, kept): (Option<&LinkNames>, Option<String>),
    ) -> Result<(Self, LinkNames), Trouble> {
        let Wanted { title, shows, is_rounded, ref viewer, .. } = *wanted;
        match shows {
            Shows::Plot { has_blocks, .. } => {
                let plot = shows.plot().map_err(Trouble::Refused)?;
                let mut plot =
                    plot.ok_or_else(|| Trouble::Refused(anyhow!("this is not a plot")))?;
                let kept = kept.map(Source::Query);
                let from = match (&plot.source, &kept) {
                    (Source::Query(_), Some(kept)) => kept,
                    // The schema tells more about a field than the answer to a query.
                    (own, _) => own,
                };
                let mut known = Known::read(reader, schema, from).await.map_err(trouble)?;
                if let Some(kept) = kept {
                    plot.source = kept;
                }
                let names = known.keep_names(&plot, names).map_err(refused)?;
                let known = Arc::new(known);
                let made = known.shape(reader, &plot, viewer.clone()).await.map_err(trouble)?;
                let mut shape = Box::new(made.1);
                shape.title = short_name(title);
                let work = move || {
                    shape.keep_shown_digits();
                    if is_rounded {
                        // The points of a scatter plot are values, and not numbers of records.
                        let is_points = matches!(plot.kind, Kind::Scatter { .. });
                        shape.round(plot.measure == Measure::Count && !is_points);
                    }
                    shape
                };
                let shape = reader.work(work).await?;
                Ok((Self::Plot { shape, has_blocks: *has_blocks }, names))
            }
            Shows::Records { collection, axes, color, layout: name } => {
                let layout = layout(name).map_err(Trouble::Refused)?;
                let source = Source::Collection(collection.clone());
                let known = Known::read(reader, schema, &source).await.map_err(trouble)?;
                let paths = axes.each_ref().map(String::as_str);
                let color = color.as_deref();
                let axes = cloud::find_axes(&known.fields(), collection, paths, color);
                let axes = axes.map_err(refused)?;
                check_axes(layout, &axes).map_err(Trouble::Refused)?;
                let from = kept.as_deref().unwrap_or(collection);
                let query = cloud::query(from, &axes, color);
                let answer = reader.rows(&query, known.zone, MOST_RECORDS).await?;
                let (title, color, zone) = (title.to_owned(), color.map(str::to_owned), known.zone);
                // The rows go away with this work.
                let work = move || {
                    check_all(answer.stats.truncated).map_err(Trouble::of_input)?;
                    let color = color.as_deref();
                    cloud::check_columns(&answer.columns, color).map_err(refused)?;
                    let text = |value: &Value<'_>| text(value, zone);
                    let data = Data::read(&answer.rows, &axes, zone, text);
                    let picture = Picture::new(&title, &data, &axes, (layout, color, None));
                    let picture = Box::new(picture);
                    let sample = picture.sample(SAMPLE);
                    Ok(Self::Records { picture, sample })
                };
                Ok((reader.work(work).await??, LinkNames::default()))
            }
        }
    }

    /// The names of all fields that other people see.
    pub fn fields(&self) -> Vec<String> {
        match self {
            Self::Plot { shape, .. } => {
                let columns = shape.table(Numbers::Shown).columns;
                columns.into_iter().map(|column| column.name).collect()
            }
            Self::Records { picture, .. } => {
                picture.fields().into_iter().map(str::to_owned).collect()
            }
        }
    }

    /// The first rows, and the number of all rows.
    pub fn sample(&self) -> (Vec<String>, usize) {
        match self {
            Self::Plot { shape, .. } => {
                let table = shape.table(Numbers::Shown);
                let cell = |value: &Value<'_>, ty: &Type| match value {
                    Value::Null => "-".to_owned(),
                    value => value.show(ty),
                };
                let rows = table.rows.iter().take(SAMPLE).map(|row| {
                    let cells =
                        row.iter().zip(&table.columns).map(|(v, column)| cell(v, &column.ty));
                    cells.collect::<Vec<_>>().join("  ")
                });
                (rows.collect(), table.rows.len())
            }
            Self::Records { picture, sample } => (sample.clone(), picture.count()),
        }
    }

    /// How the numbers are rounded. The page says it as soon as a number is long enough.
    pub fn rounding_rule(&self) -> String {
        match self {
            Self::Plot { shape, .. } => shape.rounding_rule(),
            Self::Records { picture, .. } => picture.rounding_rule(),
        }
    }

    /// The form that stays in the memory. It is refused when an answer would be too large.
    pub fn store(&self) -> Result<Drawn, Trouble> {
        Ok(match self {
            Self::Records { picture, .. } => {
                let view = View::Records(cloud_data(picture).map_err(|error| too_large(&error))?);
                let title = picture.title().to_owned();
                Drawn { title, note: "", rounding: picture.rounding(), view }
            }
            Self::Plot { shape, has_blocks } => {
                let blocks = if *has_blocks { solid_data(shape).ok() } else { None };
                let title = shape.title.clone();
                let is_points = matches!(shape.kind, Kind::Scatter { .. });
                let note = if is_points { "" } else { SMALL_GROUPS };
                // Blocks cannot show a number below zero. Then the same numbers are a flat heatmap.
                let (view, seen) = match blocks {
                    Some(blocks) => (View::Blocks(blocks), Seen::Blocks),
                    None => {
                        (flat(shape.clone()).map_err(|error| too_large(&error))?, Seen::Picture)
                    }
                };
                Drawn { title, note, rounding: shape.rounding(seen), view }
            }
        })
    }
}

/// The largest picture has the most marks and the longest numbers. Another size can have some more
/// names on an axis, so there is a part more.
fn flat(shape: Box<Shape>) -> Result<View, InputError> {
    let largest = form::fit((f64::INFINITY, f64::INFINITY));
    let size = builds::json(&form::drawing(&shape, largest, false), MAX_FILE)?.len();
    Ok(View::Flat { shape, most: (size + size / 4).min(MAX_FILE) })
}

/// The name of a group, as the desktop app shows it.
fn text(value: &Value<'_>, zone: Zone) -> String {
    match value {
        Value::Null => String::new(),
        Value::Timestamp(at) => zone.show(*at).replacen('T', " ", 1),
        value => value.to_string(),
    }
}

/// A result in the memory.
pub struct Drawn {
    title: String,
    /// A sentence of this program below the picture.
    note: &'static str,
    /// What the reader must know about the digits.
    rounding: Option<String>,
    view: View,
}

enum View {
    /// The page has its own size, so each answer has its own places.
    Flat {
        shape: Box<Shape>,
        /// No answer has more bytes for the picture.
        most: usize,
    },
    /// Finished JSON.
    Blocks(String),
    Records(String),
}

impl Drawn {
    /// The answer for a page. `number` is the one of the result, and `next` is the time in seconds
    /// until there are new numbers.
    pub fn answer(&self, size: (f64, f64), number: u64, next: u64) -> Result<Vec<u8>, InputError> {
        let flat;
        let (name, data) = match &self.view {
            View::Flat { shape, most } => {
                flat = builds::json(&form::drawing(shape, form::fit(size), false), *most)?;
                ("flat", flat.as_slice())
            }
            View::Blocks(data) => ("blocks", data.as_bytes()),
            View::Records(data) => ("records", data.as_bytes()),
        };
        let (title, note) = (json!(self.title), json!(self.note));
        let rounding = json!(self.rounding);
        let head = format!(
            "{{\"title\":{title},\"note\":{note},\"rounding\":{rounding},\"result\":{number},\"next\":{next},\
             \"view\":\"{name}\",\"data\":"
        );
        Ok([head.as_bytes(), data, b"}"].concat())
    }

    /// The most bytes of an answer, so that it gets its place in the memory before it exists.
    pub fn most(&self) -> usize {
        let data = match &self.view {
            View::Flat { most, .. } => *most,
            View::Blocks(data) | View::Records(data) => data.len(),
        };
        data + AROUND
    }

    /// The bytes that it holds.
    pub fn size(&self) -> usize {
        let view = match &self.view {
            View::Flat { shape, .. } => shape.size(),
            View::Blocks(data) | View::Records(data) => data.capacity(),
        };
        size_of::<Self>() + self.title.capacity() + view
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use lobster_plot::Bars;

    use super::*;

    /// Shapes with few and with many groups, with short and with long names.
    fn shapes() -> Vec<Shape> {
        let mut all = Vec::new();
        for (count, name) in [(1, "a"), (12, "north"), (60, "a name that is much longer <&\"'")] {
            let groups: Vec<String> = (0..count).map(|i| format!("{name} {i}")).collect();
            let values: Vec<f64> = (0..count).map(|i| f64::from(i) * 1_234.5 - 3_000.0).collect();
            for kind in [Kind::Bars(Bars::Plain), Kind::Line, Kind::Heatmap] {
                let lines = if kind == Kind::Heatmap { 7 } else { 1 };
                let series = (0..lines).map(|i| {
                    let own = (kind == Kind::Heatmap).then(|| format!("{name} line {i}"));
                    (own, values.clone())
                });
                let names = ("region", "sum of net total");
                let series = series.collect();
                all.push(Shape::of_numbers(kind.clone(), "Title", names, groups.clone(), series));
            }
        }
        all
    }

    #[test]
    fn an_answer_is_never_larger_than_its_place() {
        let title = "\"".repeat(120);
        let sides = [0.0, 240.0, 333.0, 640.0, 1_000.0, 2_000.0, 4_000.0, 1e9];
        for mut shape in shapes() {
            shape.title.clone_from(&title);
            let kind = shape.kind.clone();
            for has_blocks in [false, true] {
                let shape = Box::new(shape.clone());
                let own = shape.size();
                let drawn = Finished::Plot { shape, has_blocks }.store().ok().unwrap();
                let is_flat = matches!(drawn.view, View::Flat { .. });
                assert!(drawn.size() > if is_flat { own } else { 0 }, "{kind:?} {has_blocks}");
                for size in sides.iter().flat_map(|w| sides.map(|h| (*w, h))) {
                    let answer = drawn.answer(size, u64::MAX, u64::MAX).unwrap();
                    assert!(answer.len() <= drawn.most(), "{kind:?} {size:?} {has_blocks}");
                }
            }
        }
    }
}
