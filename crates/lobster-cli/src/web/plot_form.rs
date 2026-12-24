//! The JSON of a plot: its settings in a request, and its picture in an answer.
//!
//! The page only paints what is here. It has no rules and no layout of its own.

use std::collections::HashMap;

use lobster_core::{Column, InputError, Type, Value};
use lobster_plot::{
    Align, Amount, Axis, Bars, Bucket, Control, Kind, MAX_GROUPS, Mark, Measure, Numbers, Order,
    Paint, Place, Plot, Shape, Source, Table, picture, scale, short_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use super::api::not_valid;
use super::plot_files::FileKind;
use super::route::Step;

const KINDS: [(&str, Kind); 12] = [
    ("number", Kind::Number),
    ("bars", Kind::Bars(Bars::Plain)),
    ("grouped", Kind::Bars(Bars::Grouped)),
    ("stacked", Kind::Bars(Bars::Stacked)),
    ("shares", Kind::Bars(Bars::Share)),
    ("line", Kind::Line),
    ("area", Kind::Area),
    ("progression", Kind::Progression),
    ("pie", Kind::Pie { donut: false }),
    ("donut", Kind::Pie { donut: true }),
    ("histogram", Kind::Histogram),
    ("heatmap", Kind::Heatmap),
];
/// The one kind with a setting of its own.
const POINTS: &str = "points";
const BUCKETS: [(&str, Bucket); 5] = [
    ("day", Bucket::Day),
    ("week", Bucket::Week),
    ("month", Bucket::Month),
    ("quarter", Bucket::Quarter),
    ("year", Bucket::Year),
];
const ORDERS: [(&str, Order); 3] =
    [("natural", Order::Natural), ("largest", Order::Largest), ("smallest", Order::Smallest)];
/// The rows of a table of colors. The first chart has at most 7.
const MOST_SERIES: usize = 12;

/// The settings of a plot. Without them, the server suggests some.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    kind: String,
    x: Option<String>,
    /// The other number of a scatter plot.
    y: Option<String>,
    bucket: Option<String>,
    split: Option<String>,
    measure: String,
    field: Option<String>,
    order: String,
    limit: Option<usize>,
}

fn find<T: Clone>(all: &[(&str, T)], name: &str) -> Step<T> {
    let found = all.iter().find(|(own, _)| *own == name);
    found.map(|(_, value)| value.clone()).ok_or_else(not_valid)
}

fn name_of<T: PartialEq>(all: &[(&'static str, T)], value: &T) -> &'static str {
    all.iter().find(|(_, own)| own == value).map_or("", |(name, _)| *name)
}

impl Settings {
    pub fn of(plot: &Plot) -> Self {
        let (kind, y) = match &plot.kind {
            Kind::Scatter { y } => (POINTS, Some(y.clone())),
            kind => (name_of(&KINDS, kind), None),
        };
        let measure = match plot.measure {
            Measure::Count => "count",
            Measure::Sum(_) => "sum",
            Measure::Avg(_) => "avg",
            Measure::Min(_) => "min",
            Measure::Max(_) => "max",
        };
        Self {
            kind: kind.to_owned(),
            x: plot.x.clone(),
            y,
            bucket: plot.bucket.map(|bucket| name_of(&BUCKETS, &bucket).to_owned()),
            split: plot.split.clone(),
            measure: measure.to_owned(),
            field: plot.measure.field().map(str::to_owned),
            order: name_of(&ORDERS, &plot.order).to_owned(),
            limit: plot.limit,
        }
    }

    /// Reads the settings. `lobster-plot` checks each name against the schema of the person.
    pub fn plot(self, source: Source) -> Step<Plot> {
        let kind = match self.y {
            Some(y) if self.kind == POINTS => Kind::Scatter { y },
            None => find(&KINDS, &self.kind)?,
            Some(_) => return Err(not_valid()),
        };
        let measure = match (self.measure.as_str(), self.field) {
            ("count", None) => Measure::Count,
            ("sum", Some(field)) => Measure::Sum(field),
            ("avg", Some(field)) => Measure::Avg(field),
            ("min", Some(field)) => Measure::Min(field),
            ("max", Some(field)) => Measure::Max(field),
            _ => return Err(not_valid()),
        };
        Ok(Plot {
            source,
            kind,
            x: self.x,
            bucket: self.bucket.map(|name| find(&BUCKETS, &name)).transpose()?,
            split: self.split,
            measure,
            order: find(&ORDERS, &self.order)?,
            limit: self.limit,
        })
    }
}

/// The numbers of a chart that the page selected and drew itself, for its files.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    title: String,
    /// `bars`, `line` or `heatmap`.
    kind: String,
    x_name: String,
    value_name: String,
    split_name: Option<String>,
    groups: Vec<String>,
    /// The first and the last group have only a part of their days.
    #[serde(default)]
    parts: [bool; 2],
    /// The places of the groups on an axis of numbers.
    places: Option<Vec<f64>>,
    series: Vec<ShownSeries>,
    /// The time zone of the database, for the day in a web page.
    pub zone: String,
    /// The file that the person saves.
    pub file: Option<FileKind>,
    /// The state of the numbers that the person saw.
    pub state: Option<String>,
    /// The person exports the view in 3D and not the flat chart.
    #[serde(default)]
    pub is_solid: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShownSeries {
    name: Option<String>,
    values: Vec<Option<f64>>,
}

impl Shown {
    pub fn shape(self) -> Step<Shape> {
        let count = self.groups.len();
        let is_whole = (1..=MAX_GROUPS).contains(&count)
            && (1..=MOST_SERIES).contains(&self.series.len())
            && self.series.iter().all(|series| series.values.len() == count)
            && self.places.as_ref().is_none_or(|places| places.len() == count);
        let kind = match self.kind.as_str() {
            "bars" => Kind::Bars(Bars::Plain),
            "line" => Kind::Line,
            "heatmap" => Kind::Heatmap,
            _ => return Err(not_valid()),
        };
        // Only a table of colors has names for its lines.
        let has_names = self.series.iter().all(|series| series.name.is_some());
        if !is_whole || has_names != (kind == Kind::Heatmap) {
            return Err(not_valid());
        }
        let series = self.series.into_iter().map(|series| {
            // `of_numbers` makes a gap from a number that is not finite.
            let values = series.values.into_iter().map(|value| value.unwrap_or(f64::NAN));
            (series.name, values.collect())
        });
        let names = (self.x_name.as_str(), self.value_name.as_str());
        let mut shape = Shape::of_numbers(kind, self.title, names, self.groups, series.collect())
            .with_parts(self.parts);
        if let Some(name) = self.split_name {
            shape.split_name = Some(short_name(&name));
        }
        if let Some(places) = self.places {
            shape.axis = Axis::Numbers;
            shape.x_type = Type::Float;
            for (group, place) in shape.groups.iter_mut().zip(places) {
                group.number = Amount::from_f64(place);
            }
        }
        Ok(shape)
    }
}

/// Why there is no plot.
pub fn refusal(error: &InputError) -> Json {
    json!({ "message": error.message, "hint": error.hint })
}

pub fn controls(all: &[Control]) -> Json {
    let control = |control: &Control| {
        let choices: Vec<&str> = control.choices.iter().map(|c| c.text.as_str()).collect();
        json!({ "name": control.name, "choices": choices, "selected": control.selected })
    };
    all.iter().map(control).collect()
}

/// Each name one time. All other places have only its number, because a name can be in thousands of them.
#[derive(Default)]
struct Names {
    all: Vec<String>,
    places: HashMap<String, usize>,
}

impl Names {
    fn number(&mut self, name: &str) -> usize {
        if let Some(place) = self.places.get(name) {
            return *place;
        }
        self.all.push(name.to_owned());
        self.places.insert(name.to_owned(), self.all.len() - 1);
        self.all.len() - 1
    }
}

/// The marks in their order, and the places with numbers for the pointer. A file needs the title in
/// its picture, and the page has it above.
pub fn drawing(shape: &Shape, size: (f64, f64), has_title: bool) -> Json {
    let picture = picture(shape, size, has_title);
    let mut names = Names::default();
    let mut number = |name: &Option<String>| name.as_ref().map(|name| names.number(name));
    let spots = picture.spots.iter().map(|spot| {
        let tip = shape.tip(spot);
        let group = number(&tip.group);
        let values = tip.values.iter();
        let values =
            values.map(|value| json!([value.text, number(&value.name), value.paint.map(paint)]));
        let mut shown = json!({ "group": group, "values": values.collect::<Json>() });
        match &spot.place {
            Place::Slice(slice) => shown["path"] = slice.path().into(),
            Place::Area(area) => {
                let size = (area.right - area.left, area.bottom - area.top);
                shown["area"] = numbers([area.left, area.top, size.0.max(0.0), size.1.max(0.0)]);
                shown["look"] = match (&shape.kind, spot.series) {
                    (Kind::Scatter { .. }, _) => "dot",
                    (Kind::Heatmap, _) => "cell",
                    (_, None) => "strip",
                    _ => "",
                }
                .into();
            }
        }
        shown
    });
    let spots: Json = spots.collect();
    json!({
        "size": [size.0, size.1],
        "marks": picture.marks.iter().map(mark).collect::<Json>(),
        "names": names.all,
        "spots": spots,
    })
}

/// Two digits after the point are less than a pixel of each screen.
fn numbers<const N: usize>(all: [f64; N]) -> Json {
    all.map(|number| (number * 100.0).round() / 100.0).to_vec().into()
}

/// The name of an element, its color, its numbers or its path, and its text.
fn mark(mark: &Mark) -> Json {
    let path = mark.path();
    match mark {
        Mark::Rect(area, color) => {
            let size = (area.right - area.left, area.bottom - area.top);
            let place = numbers([area.left, area.top, size.0.max(0.0), size.1.max(0.0)]);
            json!(["rect", paint(*color), place])
        }
        Mark::Line(from, to, color) => {
            json!(["line", paint(*color), numbers([from.0, from.1, to.0, to.1])])
        }
        Mark::Curve(_, color) => json!(["curve", paint(*color), path]),
        Mark::Band(_, color, opacity) => json!(["band", paint(*color), path, opacity]),
        Mark::Slice(_, color) => json!(["slice", paint(*color), path]),
        Mark::Dot(at, radius, color) => {
            json!(["dot", paint(*color), numbers([at.0, at.1, *radius])])
        }
        Mark::Speck(at, radius, color, opacity) => {
            json!(["speck", paint(*color), numbers([at.0, at.1, *radius]), opacity])
        }
        Mark::Text { at, size, paint: color, align, text } => {
            let align = match align {
                Align::Start => "start",
                Align::Middle => "middle",
                Align::End => "end",
            };
            json!(["text", paint(*color), numbers([at.0, at.1, *size]), align, text])
        }
    }
}

/// The name of a color, and a part from 0 to 1 when it is between two colors.
fn paint(paint: Paint) -> Json {
    let part = |name: &str, part: f64| json!([name, (part * 1000.0).round() / 1000.0]);
    match paint {
        Paint::Series(i) => json!([format!("s{i}")]),
        Paint::Ink => json!(["ink"]),
        Paint::Quiet => json!(["quiet"]),
        Paint::Grid => json!(["grid"]),
        Paint::Surface => json!(["surface"]),
        Paint::Heat(at) => part("heat", at),
        Paint::Above(at) => part("above", at),
        Paint::Below(at) => part("below", at),
    }
}

/// All numbers of a picture as texts. A cell with a name has only its number.
pub fn table(shape: &Shape) -> Json {
    let Table { columns, rows } = shape.table(Numbers::Exact);
    let mut names = Names::default();
    let mut cell = |(value, column): (&Value<'_>, &Column)| -> Json {
        match value {
            Value::Null => "".into(),
            Value::Str(name) => names.number(name).into(),
            Value::Float(number) => scale::exact(*number).into(),
            Value::Int(_) | Value::Decimal(_) => {
                scale::with_separators(&value.show(&column.ty)).into()
            }
            other => other.show(&column.ty).into(),
        }
    };
    let row = |row: &Vec<Value<'_>>| row.iter().zip(&columns).map(&mut cell).collect::<Json>();
    let rows: Json = rows.iter().map(row).collect();
    json!({
        "columns": columns.iter().map(|column| column.name.as_str()).collect::<Json>(),
        "names": names.all,
        "rows": rows,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn settings_stay_the_same_on_their_way() {
        let source = || Source::Collection("orders".into());
        let kinds = KINDS.map(|(_, kind)| kind).into_iter();
        for kind in kinds.chain([Kind::Scatter { y: "total".into() }]) {
            let plot = Plot {
                x: Some("placed".into()),
                bucket: Some(Bucket::Week),
                split: Some("status".into()),
                measure: Measure::Avg("total".into()),
                order: Order::Smallest,
                limit: Some(5),
                ..Plot::new(source(), kind)
            };
            let text = serde_json::to_string(&Settings::of(&plot)).unwrap();
            let settings: Settings = serde_json::from_str(&text).unwrap();
            assert_eq!(settings.plot(source()).ok(), Some(plot), "{text}");
        }
    }
}
