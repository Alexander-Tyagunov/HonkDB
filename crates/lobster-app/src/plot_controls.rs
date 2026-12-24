//! The settings of the Plot screen, and the change of the others when one of them changes.

use eframe::egui::{ComboBox, Ui};
use lobster_core::{Catalog, Column, ID, Type};
use lobster_plot::{Bars, Bucket, Fields, Kind, Measure, Order, Plot};

use crate::grid::is_number;
use crate::space::named;
use crate::theme::palette;

type Choice<T> = (T, String);

/// The fields that a plot can use, also through one link.
pub fn columns(fields: &Fields<'_>, catalog: &Catalog) -> Vec<Column> {
    let mut all = fields.columns().to_vec();
    for column in fields.columns() {
        if let Type::Link(target) = &column.ty
            && let Ok(target) = catalog.collection(target)
        {
            let linked = target.fields.iter().map(|field| Column {
                name: format!("{}.{}", column.name, field.name),
                ty: field.ty.clone(),
            });
            all.extend(linked);
        }
    }
    // The error of `find` is about a name that a query cannot use.
    all.retain(|column| column.ty.has_order() && fields.find(&column.name).is_ok());
    all
}

fn is_category(column: &Column) -> bool {
    matches!(column.ty, Type::String | Type::Bool | Type::Choice(_))
}

/// The id is a number, but it measures nothing.
fn is_measure(column: &Column) -> bool {
    is_number(&column.ty) && column.name != ID
}

/// Returns `true` when a field can be on the x axis of a kind.
fn fits_x(kind: &Kind, column: &Column) -> bool {
    match kind {
        Kind::Scatter { .. } | Kind::Histogram => is_measure(column),
        Kind::Line | Kind::Area | Kind::Progression => column.ty.is_time() || is_measure(column),
        _ => column.name != ID,
    }
}

fn can_split(column: &Column) -> bool {
    !column.ty.is_time() && column.name != ID
}

/// Changes the settings that do not fit the kind of the plot. What has no answer stays, and
/// `check` then says what is missing.
pub fn fit(plot: &Plot, columns: &[Column]) -> Plot {
    let mut next = plot.clone();
    let kind = &plot.kind;
    let find = |name: &Option<String>| columns.iter().find(|c| Some(&c.name) == name.as_ref());
    let first = |fits: &dyn Fn(&Column) -> bool| columns.iter().find(|column| fits(column));

    let is_records = matches!(kind, Kind::Scatter { .. } | Kind::Histogram);
    let is_ordered = matches!(kind, Kind::Line | Kind::Area | Kind::Progression);
    let x = find(&plot.x).filter(|column| fits_x(kind, column)).or_else(|| {
        // A line needs an order, and the time is the best one. Other kinds need names.
        let time = first(&|column| column.ty.is_time() && fits_x(kind, column));
        let names = first(&|column| is_category(column) && fits_x(kind, column));
        let best = if is_ordered { time.or(names) } else { names.or(time) };
        best.or_else(|| first(&|column| fits_x(kind, column)))
    });
    let x = x.filter(|_| *kind != Kind::Number);
    next.x = x.map(|column| column.name.clone());
    let is_time = x.is_some_and(|column| column.ty.is_time());
    next.bucket = is_time.then(|| plot.bucket.unwrap_or(Bucket::Month));

    let must_split =
        matches!(kind, Kind::Bars(Bars::Grouped | Bars::Stacked | Bars::Share) | Kind::Heatmap);
    let split = find(&plot.split).filter(|column| can_split(column) && next.x != plot.split);
    let split = split.filter(|_| must_split || is_ordered).or_else(|| {
        let other = |column: &Column| is_category(column) && Some(&column.name) != next.x.as_ref();
        first(&other).filter(|_| must_split)
    });
    next.split = split.map(|column| column.name.clone());

    let is_whole = matches!(
        kind,
        Kind::Bars(Bars::Stacked | Bars::Share) | Kind::Pie { .. } | Kind::Progression
    ) || (*kind == Kind::Area && next.split.is_some());
    if is_records {
        next.measure = Measure::Count;
    } else if is_whole && !plot.measure.is_sum() {
        next.measure = Measure::Sum(plot.measure.field().unwrap_or_default().to_owned());
    }
    if !matches!(kind, Kind::Bars(_)) || (next.split.is_some() && !next.measure.is_sum()) {
        next.order = Order::Natural;
    }
    next.limit = plot.limit.filter(|limit| limits(kind).iter().any(|(l, _)| *l == Some(*limit)));
    next
}

/// The numbers of groups to select. The first one is for no limit.
fn limits(kind: &Kind) -> Vec<Choice<Option<usize>>> {
    let (all, some): (&str, &[usize]) = match kind {
        Kind::Bars(_) => ("All", &[5, 8, 10, 20, 50]),
        Kind::Heatmap => ("All", &[10, 20, 50]),
        Kind::Pie { .. } => ("6", &[3, 4, 5]),
        Kind::Scatter { .. } => ("2000", &[500, 1_000, 5_000]),
        _ => return Vec::new(),
    };
    let some = some.iter().map(|limit| (Some(*limit), limit.to_string()));
    [(None, all.to_owned())].into_iter().chain(some).collect()
}

fn kinds(plot: &Plot, columns: &[Column]) -> Vec<Choice<Kind>> {
    let y = match &plot.kind {
        Kind::Scatter { y } => y.clone(),
        _ => {
            let numbers = || columns.iter().filter(|column| is_measure(column));
            // The first number is for the x axis.
            let y = numbers().nth(1).or_else(|| numbers().next());
            y.map(|column| column.name.clone()).unwrap_or_default()
        }
    };
    let kinds = [
        (Kind::Bars(Bars::Plain), "Bars"),
        (Kind::Bars(Bars::Grouped), "Grouped bars"),
        (Kind::Bars(Bars::Stacked), "Stacked bars"),
        (Kind::Bars(Bars::Share), "Shares"),
        (Kind::Line, "Line"),
        (Kind::Area, "Area"),
        (Kind::Progression, "Progression"),
        (Kind::Pie { donut: false }, "Pie"),
        (Kind::Pie { donut: true }, "Donut"),
        (Kind::Scatter { y }, "Points"),
        (Kind::Histogram, "Histogram"),
        (Kind::Heatmap, "Heatmap"),
        (Kind::Number, "One number"),
    ];
    kinds.map(|(kind, name)| (kind, name.to_owned())).into()
}

/// Shows the controls that the kind uses. `plot` has settings that fit after each change.
pub fn show(ui: &mut Ui, plot: &mut Plot, columns: &[Column]) {
    let before = plot.clone();
    let named = |fits: &dyn Fn(&Column) -> bool| -> Vec<Choice<String>> {
        let fitting = columns.iter().filter(|column| fits(column));
        fitting.map(|column| (column.name.clone(), column.name.clone())).collect()
    };
    let optional = |choices: Vec<Choice<String>>| -> Vec<Choice<Option<String>>> {
        choices.into_iter().map(|(value, name)| (Some(value), name)).collect()
    };
    ui.horizontal_wrapped(|ui| {
        pick(ui, "Kind", &mut plot.kind, kinds(&before, columns));
        let is_records = matches!(plot.kind, Kind::Scatter { .. } | Kind::Histogram);
        if plot.x.is_some() {
            let kind = plot.kind.clone();
            let fields = named(&|column| fits_x(&kind, column));
            let name = if is_records { "Across" } else { "By" };
            pick(ui, name, &mut plot.x, optional(fields));
        }
        if let Some(bucket) = &mut plot.bucket {
            let sizes = [
                (Bucket::Day, "day"),
                (Bucket::Week, "week"),
                (Bucket::Month, "month"),
                (Bucket::Quarter, "quarter"),
                (Bucket::Year, "year"),
            ];
            pick(ui, "Each", bucket, sizes.map(|(size, name)| (size, name.to_owned())).into());
        }
        if let Kind::Scatter { y } = &mut plot.kind {
            pick(ui, "Up", y, named(&is_measure));
        }
        if !is_records {
            pick_measure(ui, &mut plot.measure, named(&is_measure));
        }
        let is_ordered = matches!(plot.kind, Kind::Line | Kind::Area | Kind::Progression);
        if plot.split.is_some() || is_ordered {
            let x = plot.x.clone();
            let mut fields =
                optional(named(&|column| can_split(column) && Some(&column.name) != x.as_ref()));
            if is_ordered {
                fields.insert(0, (None, "nothing".to_owned()));
            }
            pick(ui, "Split by", &mut plot.split, fields);
        }
        if matches!(plot.kind, Kind::Bars(_)) {
            let orders = [
                (Order::Natural, "by name"),
                (Order::Largest, "largest first"),
                (Order::Smallest, "smallest first"),
            ];
            let orders = orders.map(|(order, name)| (order, name.to_owned()));
            pick(ui, "Order", &mut plot.order, orders.into());
        }
        let limits = limits(&plot.kind);
        if !limits.is_empty() {
            pick(ui, "At most", &mut plot.limit, limits);
        }
    });
    if *plot != before {
        *plot = fit(plot, columns);
    }
}

fn pick_measure(ui: &mut Ui, measure: &mut Measure, fields: Vec<Choice<String>>) {
    let field = measure.field().map(str::to_owned);
    // Another function keeps the field.
    let Some(path) = field.clone().or_else(|| fields.first().map(|(path, _)| path.clone())) else {
        return;
    };
    let of = |path: &str| {
        let path = || path.to_owned();
        [
            (Measure::Count, "number of records"),
            (Measure::Sum(path()), "sum"),
            (Measure::Avg(path()), "average"),
            (Measure::Min(path()), "lowest"),
            (Measure::Max(path()), "highest"),
        ]
        .map(|(measure, name)| (measure, name.to_owned()))
    };
    pick(ui, "Show", measure, of(&path).into());
    let Some(mut path) = field.filter(|_| *measure != Measure::Count) else { return };
    pick(ui, "Of", &mut path, fields);
    let function = std::mem::discriminant(&*measure);
    let same = of(&path).into_iter().find(|(m, _)| std::mem::discriminant(m) == function);
    if let Some((same, _)) = same {
        *measure = same;
    }
}

/// One control: what it changes, and its value.
fn pick<T: PartialEq>(ui: &mut Ui, name: &str, value: &mut T, choices: Vec<Choice<T>>) {
    let shown = choices.iter().find(|(choice, _)| choice == value);
    let shown = shown.map_or("", |(_, text)| text.as_str());
    let text = named(name, shown, palette(ui));
    ComboBox::from_id_salt(("plot", name)).selected_text(text).show_ui(ui, |ui| {
        for (choice, text) in choices {
            ui.selectable_value(value, choice, text);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lobster_plot::Source;

    fn columns() -> Vec<Column> {
        let column = |name: &str, ty| Column { name: name.to_owned(), ty };
        vec![
            column(ID, Type::Int),
            column("status", Type::String),
            column("placed", Type::Date),
            column("total", Type::Decimal),
            column("country", Type::String),
        ]
    }

    fn plot(kind: Kind) -> Plot {
        fit(&Plot::new(Source::Collection("orders".into()), kind), &columns())
    }

    #[test]
    fn a_kind_gets_fields_that_fit() {
        let line = plot(Kind::Line);
        assert_eq!((line.x.as_deref(), line.bucket), (Some("placed"), Some(Bucket::Month)));
        assert_eq!(line.split, None);
        let stacked = plot(Kind::Bars(Bars::Stacked));
        assert_eq!(stacked.x.as_deref(), Some("status"));
        assert_eq!(stacked.split.as_deref(), Some("country"));
        assert_eq!(plot(Kind::Histogram).x.as_deref(), Some("total"));
        assert_eq!(plot(Kind::Number).x, None);
    }

    #[test]
    fn a_new_kind_keeps_the_settings_that_fit() {
        let mean = Measure::Avg("total".into());
        let bars = Plot {
            x: Some("country".into()),
            measure: mean.clone(),
            order: Order::Largest,
            limit: Some(20),
            ..plot(Kind::Bars(Bars::Plain))
        };
        assert_eq!(fit(&bars, &columns()), bars);
        let pie = fit(&Plot { kind: Kind::Pie { donut: true }, ..bars }, &columns());
        assert_eq!(pie.x.as_deref(), Some("country"));
        // Averages have no total, so a pie of them would be wrong.
        assert_eq!(pie.measure, Measure::Sum("total".into()));
        assert_eq!((pie.order, pie.limit), (Order::Natural, None));
    }
}
