//! The numbers of the Charts page as plots of `lobster-plot`, for their files.
//!
//! A plot here has only what its chart shows. The names of small groups that the chart leaves out
//! are not there.

use lobster_core::{Column, Date, Type, Value};
use lobster_plot::{
    Amount, Axis, Bars, Kind as PlotKind, Shape, Table, cloud, short_name, sort_rows,
};

use crate::charts::{Chart, Kind, or_empty, percent};
use crate::relief;
use crate::scale::{month_name, short};

/// The plot of a chart. Its drawing has upright bars, also for the charts with names on the left.
pub fn of_chart(chart: &Chart) -> Shape {
    let bars = PlotKind::Bars(Bars::Plain);
    let (kind, groups): (_, Vec<(String, f64)>) = match &chart.kind {
        Kind::Bars { bars: list, .. }
        | Kind::Changes { bars: list, .. }
        | Kind::Columns { bars: list, .. } => {
            (bars, list.iter().map(|(name, value)| (or_empty(name).to_owned(), *value)).collect())
        }
        Kind::Time(time) => {
            let last = time.values.len() - 1;
            let month = |(i, value): (usize, &f64)| {
                let is_part = (i == 0 && time.partial[0]) || (i == last && time.partial[1]);
                let name = month_name(time.first + i as i64);
                (if is_part { format!("{name} (a part)") } else { name }, *value)
            };
            (PlotKind::Line, time.values.iter().enumerate().map(month).collect())
        }
        Kind::Share { points, .. } => {
            (PlotKind::Line, points.iter().map(|(x, y)| (percent(*x), y * 100.0)).collect())
        }
        Kind::Histogram { start, step, counts, .. } => {
            let name = |i: usize| {
                let from = start + step * i as f64;
                format!("{} to {}", short(from), short(from + step))
            };
            (bars, counts.iter().enumerate().map(|(i, n)| (name(i), f64::from(*n))).collect())
        }
    };
    let (names, values) = groups.into_iter().unzip();
    let axes = (chart.axes.0.as_str(), chart.axes.1.as_str());
    let mut shape = Shape::of_numbers(kind, &chart.title, axes, names, vec![(None, values)]);
    if let Kind::Share { points, .. } = &chart.kind {
        // The parts of the records are numbers, so the line has their real distances.
        shape.axis = Axis::Numbers;
        shape.x_type = Type::Float;
        for (group, (x, _)) in shape.groups.iter_mut().zip(points) {
            group.number = Amount::from_f64(x * 100.0);
        }
    }
    shape
}

/// The plot of the first table: one line of colors for each name.
pub fn of_table(table: &relief::Table) -> Shape {
    let columns = (0..table.values[0].len()).map(|column| table.column_name(column)).collect();
    let rows = table.names.iter().zip(&table.values);
    let series = rows.map(|(name, values)| (Some(or_empty(name).to_owned()), values.clone()));
    let (across, down) = table.axis_names();
    let mut shape = Shape::of_numbers(
        PlotKind::Heatmap,
        &table.title,
        (&across, &table.measure),
        columns,
        series.collect(),
    );
    shape.split_name = Some(short_name(&down));
    shape
}

/// The points of the 3D view. The view shows no id, so the table has none.
///
/// `axes` are the axes that the view uses, with their positions in the values. `color` is the
/// field of the groups, and `group` is the only group that the person selected.
pub fn of_points(
    data: &cloud::Data,
    axes: &[(usize, &cloud::Axis)],
    color: Option<&str>,
    group: Option<usize>,
) -> Table<'static> {
    let axis = |(_, axis): &(usize, &cloud::Axis)| {
        let ty = if axis.is_date { Type::Date } else { Type::Float };
        Column { name: axis.path.clone(), ty }
    };
    let mut columns: Vec<Column> = axes.iter().map(axis).collect();
    columns.extend(color.map(|name| Column { name: name.to_owned(), ty: Type::String }));
    let points = data.values.iter().zip(data.groups.iter().map(|group| usize::from(*group)));
    let points = points.filter(|(_, own)| group.is_none_or(|group| group == *own));
    let row = |(values, own): (&[f64; 3], usize)| {
        let value = |(i, axis): &(usize, &cloud::Axis)| {
            if axis.is_date {
                Date::from_days(values[*i] as i64).map_or(Value::Null, Value::Date)
            } else {
                Value::Float(values[*i])
            }
        };
        let mut row: Vec<Value<'static>> = axes.iter().map(value).collect();
        if color.is_some() {
            row.push(Value::Str(or_empty(&data.names[own]).to_owned().into()));
        }
        row
    };
    let mut rows: Vec<_> = points.map(row).collect();
    sort_rows(&mut rows);
    Table { columns, rows }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use lobster_plot::Numbers;

    use super::*;
    use crate::charts::Time;

    fn chart(kind: Kind) -> Chart {
        let axes = ("status".to_owned(), "Sum of total".to_owned());
        let (title, what, query) = ("A title".into(), String::new(), String::new());
        Chart { title, what, query, axes, kind, plot: None }
    }

    #[test]
    fn a_chart_gives_the_numbers_that_it_shows() {
        let bars = vec![(String::new(), 12_345.67), ("paid".to_owned(), -2.0)];
        let shape = of_chart(&chart(Kind::Bars { bars, total: 99_999.0 }));
        let table = shape.table(Numbers::Shown);
        let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["status", "Sum of total"]);
        assert_eq!(table.rows[0], [Value::Str("Empty".into()), Value::Float(12_300.0)]);
        assert_eq!(table.rows[1], [Value::Str("paid".into()), Value::Float(-2.0)]);
        assert_eq!(shape.table(Numbers::Exact).rows[0][1], Value::Float(12_345.67));
        // The total is not in the chart.
        assert_eq!(table.rows.len(), 2);
    }

    #[test]
    fn a_month_without_all_days_says_so() {
        let time = Time { first: 24_300, values: vec![9.0, 2.0, 5.0], partial: [false, true] };
        let shape = of_chart(&chart(Kind::Time(time)));
        let names: Vec<&str> = shape.groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(names, ["Jan 2025", "Feb 2025", "Mar 2025 (a part)"]);
    }

    #[test]
    fn the_points_have_no_id_and_only_the_axes_of_the_view() {
        let data = cloud::Data {
            ids: vec![71, 72],
            values: vec![[0.0, 5.5, 8.0], [1.0, 6.5, 9.0]],
            groups: vec![0, 1],
            names: vec!["open".into(), "paid".into()],
            ..cloud::Data::default()
        };
        let axis = |path: &str, is_date| cloud::Axis { path: path.into(), is_date };
        let (placed, total) = (axis("placed", true), axis("total", false));
        let table = of_points(&data, &[(0, &placed), (1, &total)], Some("status"), Some(1));
        let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["placed", "total", "status"]);
        let day = Value::Date(Date::from_days(1).unwrap());
        assert_eq!(table.rows, [vec![day, Value::Float(6.5), Value::Str("paid".into())]]);

        // The highest total is the first record, and the last row.
        let data = cloud::Data { values: vec![[0.0, 9.5, 0.0], [0.0, 6.5, 0.0]], ..data };
        let rows = of_points(&data, &[(1, &total)], None, None).rows;
        assert_eq!(rows, [[Value::Float(6.5)], [Value::Float(9.5)]]);
    }
}
