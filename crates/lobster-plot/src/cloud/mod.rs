//! The 3D view of single records: each record is a point, and its fields say where it stands.

mod layout;

use lobster_core::{Column, Date, ID, InputError, Type, Value, Zone};

pub use layout::{Axis, HALF, Label, Layout, Shape, Vec3, View, build, random, ring_axes};

use crate::name::{short_name, shorten};
use crate::text::Text;
use crate::{Fields, Result, scale};

/// Above this number, one point is more than one record.
pub const MAX_POINTS: usize = 150_000;
/// The groups with a color of their own. More colors are not different enough for all eyes.
pub const COLORS: usize = 3;

/// The largest number of a page. A larger one can make the size of an axis infinite.
pub(crate) const MAX_NUMBER: f64 = 1e300;

/// The records of one selection of axes.
#[derive(Clone, Default)]
pub struct Data {
    /// The id of each record, for the app. A [`Picture`] has none.
    pub ids: Vec<u64>,
    /// The values on the three axes. A date is a number of days.
    pub values: Vec<[f64; 3]>,
    /// The position in `names` of each record.
    pub groups: Vec<u8>,
    /// The three largest groups, and then the others as one.
    pub names: Vec<String>,
    /// The lowest and the highest value on each axis.
    pub ranges: [(f64, f64); 3],
    /// One point is this number of records.
    pub step: usize,
    /// Records without a value on one of the axes.
    pub skipped: usize,
}

/// Finds the axes of a view by their names, and checks that all names can stand in [`query`].
///
/// # Errors
///
/// Returns an error for a name that is not there, for an axis that is not a number or a date, and for
/// a color that has no groups, as a file.
pub fn find_axes(
    fields: &Fields<'_>,
    collection: &str,
    paths: [&str; 3],
    color: Option<&str>,
) -> Result<[Axis; 3]> {
    fields.check_collection(collection)?;
    if let Some(color) = color {
        let ty = fields.find(color)?;
        if !ty.has_order() {
            let text = format!("'{color}' is a {}, which has no groups", ty.short_name());
            return Err(InputError::new(text));
        }
    }
    let axis = |path: &str| match fields.find(path)? {
        Type::Date | Type::Timestamp => Ok(Axis { path: path.to_owned(), is_date: true }),
        Type::Int | Type::Decimal | Type::Float | Type::Money(_) => {
            Ok(Axis { path: path.to_owned(), is_date: false })
        }
        _ => Err(InputError::new(format!("'{path}' is not a number or a date"))),
    };
    let [x, y, z] = paths;
    Ok([axis(x)?, axis(y)?, axis(z)?])
}

/// The query for the rows of [`Data::read`].
pub fn query(collection: &str, axes: &[Axis; 3], color: Option<&str>) -> String {
    let [x, y, z] = [0, 1, 2].map(|i| &axes[i].path);
    let color = color.map(|color| format!(", c = {color}")).unwrap_or_default();
    format!("{collection} | select r = {ID}, x = {x}, y = {y}, z = {z}{color}")
}

/// Checks that an answer has the columns of [`query`] and no other, before [`Data::read`].
///
/// # Errors
///
/// Returns an error for another, a missing or an additional column, and for another order.
pub fn check_columns(answer: &[Column], color: Option<&str>) -> Result<()> {
    let all = ["r", "x", "y", "z", "c"];
    crate::query::check_columns(answer, if color.is_some() { &all } else { &all[..4] })
}

impl Data {
    /// Reads the rows of [`query`]. `text` gives the name of a group.
    pub fn read(
        rows: &[Vec<Value<'_>>],
        axes: &[Axis; 3],
        zone: Zone,
        text: impl Fn(&Value<'_>) -> String,
    ) -> Self {
        let number = |i: usize, value: &Value<'_>| match value {
            Value::Date(date) if axes[i].is_date => Some(f64::from(date.days())),
            Value::Timestamp(time) if axes[i].is_date => Some(f64::from(zone.date(*time).days())),
            value => value.as_f64().filter(|v| v.is_finite()),
        };
        let mut data = Self { step: rows.len().div_ceil(MAX_POINTS).max(1), ..Self::default() };
        let mut names: Vec<(String, usize)> = Vec::new();
        let mut found = Vec::new();
        for row in rows.iter().step_by(data.step) {
            let [id, x, y, z, color @ ..] = row.as_slice() else { continue };
            let (Some(id), Some(x), Some(y), Some(z)) =
                (id.as_f64(), number(0, x), number(1, y), number(2, z))
            else {
                data.skipped += data.step;
                continue;
            };
            data.ids.push(id as u64);
            data.values.push([x, y, z]);
            let name = color.first().map(&text).unwrap_or_default();
            let at = names.iter().position(|(n, _)| *n == name).unwrap_or_else(|| {
                names.push((name, 0));
                names.len() - 1
            });
            names[at].1 += 1;
            found.push(at);
        }
        // The largest groups get the colors. The name decides between equal sizes.
        let mut order: Vec<usize> = (0..names.len()).collect();
        order.sort_by(|a, b| names[*b].1.cmp(&names[*a].1).then(names[*a].0.cmp(&names[*b].0)));
        let mut rank = vec![0_u8; names.len()];
        for (place, i) in order.iter().enumerate() {
            rank[*i] = place.min(COLORS) as u8;
        }
        data.groups = found.into_iter().map(|i| rank[i]).collect();
        data.names = order.iter().take(COLORS + 1).map(|i| names[*i].0.clone()).collect();
        if names.len() > COLORS + 1 {
            data.names[COLORS] = format!("{} others", names.len() - COLORS);
        }
        let others = if names.len() > COLORS + 1 { COLORS } else { usize::MAX };
        shorten(data.names.iter_mut().enumerate().map(|(i, name)| (name, i != others)));
        data.measure();
        data
    }

    fn measure(&mut self) {
        for i in 0..3 {
            let values = self.values.iter().map(|v| v[i]);
            let range = values.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
            self.ranges[i] = if range.0 <= range.1 { range } else { (0.0, 0.0) };
        }
    }

    /// How many records there are, in a sentence.
    pub fn summary(&self) -> String {
        let count = scale::with_separators(&self.values.len().to_string());
        let mut text = match self.step {
            0 | 1 => format!("{count} records, one point each"),
            step => format!("{count} points, one for every {step} records"),
        };
        if self.skipped > 0 {
            let skipped = scale::with_separators(&self.skipped.to_string());
            text += &format!(". {skipped} have an empty value and are not here");
        }
        text
    }
}

/// What the 3D view shows, for a file. It has no id, no name of a record and no hidden axis.
#[derive(Clone)]
pub struct Picture {
    title: String,
    data: Data,
    axes: [Axis; 3],
    layout: Layout,
    color: Option<String>,
    /// The position of the first name among the colors. A selected group keeps its color.
    first: usize,
}

impl Picture {
    /// Keeps only what the layout shows, with the rounded numbers of an axis. `color` is the field
    /// of the groups, and `group` is the only group that the person selected.
    ///
    /// The places come from the rounded numbers too, so they do not tell the exact ones. The order
    /// of the points comes from their numbers, so it does not tell the order of the records.
    pub fn new(
        title: &str,
        data: &Data,
        axes: &[Axis; 3],
        (layout, color, group): (Layout, Option<&str>, Option<usize>),
    ) -> Self {
        let shown = |values: &[f64; 3]| {
            [0, 1, 2].map(|i| match &axes[i] {
                _ if !layout.has_axis(i, axes) => 0.0,
                axis if axis.is_date => values[i],
                _ => scale::rounded(values[i]),
            })
        };
        let points = data.values.iter().zip(&data.groups);
        let points =
            points.filter(|(_, own)| group.is_none_or(|group| group == usize::from(**own)));
        let mut points: Vec<(u8, [f64; 3])> =
            points.map(|(values, own)| (*own, shown(values))).collect();
        points.sort_by(|(a, left), (b, right)| {
            let values = left.iter().zip(right).map(|(a, b)| a.total_cmp(b));
            values.fold(a.cmp(b), std::cmp::Ordering::then)
        });
        let mut own = Data { step: data.step, ..Data::default() };
        (own.groups, own.values) = points.into_iter().unzip();
        match group {
            // The other groups, and the records that are nowhere, are not a part of this one.
            Some(group) => {
                own.groups.fill(0);
                own.names.extend(data.names.get(group).cloned());
            }
            None => {
                own.names.clone_from(&data.names);
                own.skipped = data.skipped;
            }
        }
        own.measure();
        let color = color.map(str::to_owned);
        let (title, first) = (short_name(title), group.unwrap_or(0));
        Self { title, data: own, axes: axes.clone(), layout, color, first }
    }

    /// The name of the view.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The number of points.
    pub fn count(&self) -> usize {
        self.data.values.len()
    }

    /// The fields whose values are in the file.
    pub fn fields(&self) -> Vec<&str> {
        let axes = self.shown_axes().map(|(_, axis)| axis.path.as_str());
        axes.chain(self.color.as_deref()).collect()
    }

    /// The texts of the first points, for a person who decides about them.
    pub fn sample(&self, most: usize) -> Vec<String> {
        let points = self.data.values.iter().zip(&self.data.groups).take(most);
        let line = |(values, group): (&[f64; 3], &u8)| {
            let axes = self.shown_axes();
            let mut texts: Vec<String> =
                axes.map(|(i, axis)| value_text(axis, values[i])).collect();
            if self.color.is_some() {
                texts.extend(self.data.names.get(usize::from(*group)).cloned());
            }
            texts.join("  ")
        };
        points.map(line).collect()
    }

    /// The axes of the layout, with their positions in the values.
    fn shown_axes(&self) -> impl Iterator<Item = (usize, &Axis)> {
        self.axes.iter().enumerate().filter(|(i, _)| self.layout.has_axis(*i, &self.axes))
    }

    /// The numbers on the axes, without the dates.
    pub(crate) fn numbers(&self) -> impl Iterator<Item = f64> {
        let axes = self.shown_axes().filter(|(_, axis)| !axis.is_date);
        axes.flat_map(|(i, _)| self.data.values.iter().map(move |values| values[i]))
    }

    /// Returns `false` when a number is too large for the size of its axis.
    pub(crate) fn fits(&self) -> bool {
        self.data.values.iter().flatten().all(|value| value.abs() <= MAX_NUMBER)
    }

    /// Writes the numbers, names and places as JSON. `text` writes a text of JSON.
    pub(crate) fn write_json(&self, out: &mut Text, text: impl Fn(&str) -> String) {
        let data = &self.data;
        // The walls stand behind the points, so there is one picture for each pair of them.
        let far = [[-1.0, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]];
        let shapes = far.map(|far| build(data, &self.axes, self.layout, far));
        let color = self.color.as_deref().map_or_else(|| "null".to_owned(), &text);
        let head =
            [("title", text(&self.title)), ("note", text(&data.summary())), ("color", color)];
        let view = self.layout.view().map(|part| part.to_string());
        let sizes = [
            ("first", self.first.to_string()),
            ("radius", shapes[0].radius.to_string()),
            ("floorLight", shapes[0].floor_light.to_string()),
            ("view", format!("[{}]", view.join(","))),
        ];
        out.push('{');
        for (name, value) in head.into_iter().chain(sizes) {
            out.push_str(&format!("\"{name}\":{value},"));
        }
        out.push_str("\"names\":");
        write_list(out, data.names.iter().map(|name| text(name)));
        out.push_str(",\"axes\":[");
        for (i, (at, axis)) in self.shown_axes().enumerate() {
            let start = if i == 0 { "" } else { "," };
            let (name, is_date) = (text(&axis.path), axis.is_date);
            out.push_str(&format!("{start}{{\"name\":{name},\"isDate\":{is_date},\"values\":"));
            write_list(out, data.values.iter().map(|values| values[at].to_string()));
            out.push('}');
        }
        out.push_str("],\"groups\":");
        write_list(out, data.groups.iter().map(u8::to_string));
        out.push_str(",\"places\":");
        write_list(out, shapes[0].places.iter().flatten().map(|part| short(*part)));
        out.push_str(",\"walls\":[");
        for (i, shape) in shapes.iter().enumerate() {
            out.push_str(if i == 0 { "{\"lines\":" } else { ",{\"lines\":" });
            write_list(out, shape.lines.iter().flatten().map(|part| short(*part)));
            out.push_str(",\"labels\":");
            write_list(
                out,
                shape.labels.iter().map(|label| {
                    let [x, y, z] = label.at.map(short);
                    format!("[{x},{y},{z},{},{}]", text(&label.text), u8::from(label.is_name))
                }),
            );
            out.push('}');
        }
        out.push_str("]}");
    }
}

/// Writes finished values of JSON as a list.
pub(crate) fn write_list(out: &mut Text, values: impl Iterator<Item = String>) {
    out.push('[');
    for (i, value) in values.enumerate() {
        if out.is_full() {
            return;
        }
        if i > 0 {
            out.push(',');
        }
        out.push_str(&value);
    }
    out.push(']');
}

/// A place with three digits, which is less than a pixel of the picture.
fn short(part: f32) -> String {
    ((f64::from(part) * 1000.0).round() / 1000.0).to_string()
}

/// The text of a value on an axis.
pub fn value_text(axis: &Axis, value: f64) -> String {
    if axis.is_date {
        return Date::from_days(value as i64).map(|d| d.to_string()).unwrap_or_default();
    }
    scale::exact(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(path: &str, is_date: bool) -> Axis {
        Axis { path: path.into(), is_date }
    }

    fn data() -> Data {
        Data {
            ids: vec![712_345, 712_346, 712_347],
            values: vec![
                [20_000.0, 98_765.4, 271_828.0],
                [20_001.0, 5.0, 1.0],
                [20_002.0, 7.0, 2.0],
            ],
            groups: vec![1, 0, 0],
            names: vec!["paid".into(), "secret".into()],
            ranges: [(20_000.0, 20_002.0), (5.0, 98_765.4), (1.0, 271_828.0)],
            step: 1,
            skipped: 4,
        }
    }

    fn picture(layout: Layout, group: Option<usize>) -> Picture {
        let axes = [axis("placed", true), axis("total", false), axis("weight", false)];
        Picture::new("Sales", &data(), &axes, (layout, Some("status"), group))
    }

    fn json(picture: &Picture) -> String {
        let mut out = Text::new(1 << 20);
        picture.write_json(&mut out, |text| format!("\"{text}\""));
        out.finish().unwrap_or_default()
    }

    #[test]
    fn a_picture_has_only_what_the_layout_shows() {
        let flat = picture(Layout::Flat, None);
        assert_eq!(flat.fields(), ["placed", "total", "status"]);
        let written = json(&flat);
        assert!(written.contains("98800") && written.contains("3 records"), "{written}");
        for hidden in ["7123", "98765", "weight", "27182", "272000"] {
            assert!(!written.contains(hidden), "{hidden}: {written}");
        }
        assert_eq!(picture(Layout::Stacks, None).fields(), ["placed", "status"]);
        assert_eq!(picture(Layout::Space, None).fields().len(), 4);
    }

    #[test]
    fn a_selected_group_hides_the_others() {
        let paid = picture(Layout::Flat, Some(0));
        assert_eq!(paid.count(), 2);
        let written = json(&paid);
        for hidden in ["secret", "98800", "20000", "empty value"] {
            assert!(!written.contains(hidden), "{hidden}: {written}");
        }
    }

    #[test]
    fn the_order_of_the_points_is_not_the_order_of_the_records() {
        let mut other = data();
        other.values.reverse();
        other.groups.reverse();
        let axes = [axis("placed", true), axis("total", false), axis("weight", false)];
        let other = Picture::new("Sales", &other, &axes, (Layout::Stacks, Some("status"), None));
        assert!(!json(&other).is_empty());
        assert_eq!(json(&other), json(&picture(Layout::Stacks, None)));
    }
}
