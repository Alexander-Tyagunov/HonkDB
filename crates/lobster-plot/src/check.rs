//! Which settings fit together, and a first plot for new data.

use lobster_core::{InputError, Type};

use crate::plot::Bars;
use crate::{
    Bucket, Fields, Kind, MAX_GROUPS, MAX_POINTS, MAX_SLICES, Measure, Order, Plot, Result, Source,
};

/// The bars of a suggestion.
const FIRST_BARS: usize = 8;

/// Says whether a plot fits its fields. The error is a short reason for a person.
pub fn check(plot: &Plot, fields: &Fields<'_>) -> Result<()> {
    if let Source::Collection(name) = &plot.source {
        fields.check_collection(name)?;
    }
    check_measure(plot, fields)?;
    check_x(plot, fields)?;
    check_split(plot, fields)?;
    check_order(plot)
}

pub(crate) fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float | Type::Decimal | Type::Money(_))
}

fn check_measure(plot: &Plot, fields: &Fields<'_>) -> Result<()> {
    if let Some(field) = plot.measure.field() {
        must_be_number(fields, field)?;
    }
    let name = plot.kind.name();
    if matches!(plot.kind, Kind::Scatter { .. } | Kind::Histogram) && plot.measure != Measure::Count
    {
        return Err(InputError::new(format!("{name} shows records, so it has no other measure"))
            .hint("select the number of records"));
    }
    let needs_sum = plot.kind.is_whole(plot.split.is_some()) || plot.kind == Kind::Progression;
    if needs_sum && !plot.measure.is_sum() {
        return Err(InputError::new(format!("{name} needs numbers that make a total"))
            .hint("select the number of records or a sum"));
    }
    Ok(())
}

fn check_x(plot: &Plot, fields: &Fields<'_>) -> Result<()> {
    let name = plot.kind.name();
    let x = match (&plot.kind, &plot.x) {
        (Kind::Number, None) => return no_bucket(plot),
        (Kind::Number, Some(_)) => {
            return Err(InputError::new("a number has no groups").hint("select bars instead"));
        }
        (_, None) => return Err(InputError::new(format!("{name} needs a field for its groups"))),
        (_, Some(x)) => x,
    };
    if let Kind::Scatter { y } = &plot.kind {
        must_be_number(fields, y)?;
    }
    if matches!(plot.kind, Kind::Scatter { .. } | Kind::Histogram) {
        must_be_number(fields, x)?;
        return no_bucket(plot);
    }
    let ty = fields.find(x)?;
    if !ty.has_order() {
        return Err(InputError::new(format!(
            "'{x}' is a {}, which has no groups",
            ty.short_name()
        )));
    }
    if ty.is_time() {
        if plot.bucket.is_none() {
            return Err(InputError::new(format!(
                "'{x}' is a time, so it needs a size of the groups"
            ))
            .hint("select days, weeks, months, quarters or years"));
        }
        return Ok(());
    }
    if plot.kind.is_ordered() && !is_number(&ty) {
        return Err(InputError::new(format!("{name} needs a date or a number, and '{x}' is text"))
            .hint("select bars instead, or keep the date itself in the query"));
    }
    no_bucket(plot)
}

fn no_bucket(plot: &Plot) -> Result<()> {
    match plot.bucket {
        Some(_) => Err(InputError::new("only a date or a time has days, weeks or months")),
        None => Ok(()),
    }
}

fn check_split(plot: &Plot, fields: &Fields<'_>) -> Result<()> {
    let name = plot.kind.name();
    let Some(split) = &plot.split else {
        return match plot.kind {
            Kind::Bars(Bars::Grouped | Bars::Stacked | Bars::Share) | Kind::Heatmap => {
                Err(InputError::new(format!("{name} needs a second field")))
            }
            _ => Ok(()),
        };
    };
    if matches!(
        plot.kind,
        Kind::Number
            | Kind::Bars(Bars::Plain)
            | Kind::Pie { .. }
            | Kind::Scatter { .. }
            | Kind::Histogram
    ) {
        return Err(InputError::new(format!("{name} has only one series"))
            .hint("remove the second field, or select grouped or stacked bars"));
    }
    let ty = fields.find(split)?;
    if !ty.has_order() || ty.is_time() {
        let text = format!("'{split}' is a {}, which makes no series", ty.short_name());
        return Err(InputError::new(text));
    }
    Ok(())
}

fn check_order(plot: &Plot) -> Result<()> {
    let name = plot.kind.name();
    if plot.order != Order::Natural {
        if !matches!(plot.kind, Kind::Bars(_)) {
            return Err(InputError::new(format!("{name} has its own order")));
        }
        if plot.split.is_some() && !plot.measure.is_sum() {
            return Err(InputError::new("these bars have no total to sort by"));
        }
    }
    let Some(limit) = plot.limit else { return Ok(()) };
    let range = match plot.kind {
        Kind::Bars(_) | Kind::Heatmap => 1..=MAX_GROUPS,
        Kind::Pie { .. } => 2..=MAX_SLICES,
        Kind::Scatter { .. } => 1..=MAX_POINTS,
        _ => return Err(InputError::new(format!("{name} always shows all its groups"))),
    };
    if range.contains(&limit) {
        return Ok(());
    }
    let (from, to) = (range.start(), range.end());
    Err(InputError::new(format!("{name} can show from {from} to {to} groups")))
}

fn must_be_number(fields: &Fields<'_>, path: &str) -> Result<()> {
    let ty = fields.find(path)?;
    if is_number(&ty) {
        return Ok(());
    }
    Err(InputError::new(format!("'{path}' is a {}, not a number", ty.short_name())))
}

/// A good first plot: the time first, then groups, then the size of a number.
pub fn suggest(source: Source, fields: &Fields<'_>) -> Plot {
    let first = |fits: fn(&Type) -> bool| {
        let mut columns = fields.columns().iter().filter(|column| fits(&column.ty));
        // A name that a query cannot use gives an error here.
        columns.find(|column| fields.find(&column.name).is_ok()).map(|column| column.name.clone())
    };
    let money = first(|ty| matches!(ty, Type::Money(_)));
    let plot = Plot {
        measure: money.map_or(Measure::Count, Measure::Sum),
        ..Plot::new(source, Kind::Number)
    };
    if let Some(time) = first(Type::is_time) {
        let bucket = Some(Bucket::Month);
        return Plot { kind: Kind::Bars(Bars::Plain), x: Some(time), bucket, ..plot };
    }
    let group = first(|ty| matches!(ty, Type::Choice(_)))
        .or_else(|| first(|ty| matches!(ty, Type::Bool)))
        .or_else(|| first(|ty| matches!(ty, Type::String)));
    if let Some(group) = group {
        return Plot {
            kind: Kind::Bars(Bars::Plain),
            x: Some(group),
            order: Order::Largest,
            limit: Some(FIRST_BARS),
            ..plot
        };
    }
    // The id is a number too, but its steps say nothing.
    let mut numbers = fields.columns().iter().filter(|c| is_number(&c.ty) && c.name != "id");
    match numbers.find(|column| fields.find(&column.name).is_ok()) {
        Some(number) => Plot {
            kind: Kind::Histogram,
            x: Some(number.name.clone()),
            measure: Measure::Count,
            ..plot
        },
        None => plot,
    }
}
