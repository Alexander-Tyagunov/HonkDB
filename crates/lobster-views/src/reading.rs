//! From the settings of a view to its numbers, on one snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use lobster_core::{Catalog, Error, ErrorCode, InputError, QueryOptions, Snapshot, Timestamp};
use lobster_plot::{
    Fields, GroupNames, Kind, LinkNames, MAX_ROWS, Measure, Numbers, Plot, Shape, check,
    counted_query, first_query, link_names, live_page, shape_of_known_groups,
    shape_of_large_groups, short_name,
};

use crate::{Confirmed, Draft, Preview};

/// The time for all queries of one page.
const TIME: Duration = Duration::from_secs(10);
/// The rows of a preview.
const SAMPLE: usize = 50;
/// All names and formulas that an owner confirmed.
const MOST_CONFIRMED: usize = 64 << 10;

/// Why there are no numbers.
#[derive(Debug)]
pub(crate) enum Trouble {
    /// Another try can work, so an earlier page is still right.
    Later(String),
    /// The view does not fit the database, so nobody may see an earlier page.
    Refused(String),
}

impl Trouble {
    pub(crate) fn text(&self) -> &str {
        let (Self::Later(text) | Self::Refused(text)) = self;
        text
    }
}

impl From<InputError> for Trouble {
    fn from(error: InputError) -> Self {
        let is_later = matches!(
            error.code,
            ErrorCode::QueryTimeout | ErrorCode::QueryTooLarge | ErrorCode::Canceled
        );
        let text = error.to_string();
        if is_later { Self::Later(text) } else { Self::Refused(text) }
    }
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        match error {
            Error::Input(error) => error.into(),
            error => Self::Later(format!("cannot read the database: {error}")),
        }
    }
}

impl From<anyhow::Error> for Trouble {
    fn from(error: anyhow::Error) -> Self {
        Self::Refused(format!("{error:#}"))
    }
}

/// What a query of a view can use.
#[derive(Clone)]
pub(crate) struct Limits {
    pub memory: usize,
    pub stop: Arc<AtomicBool>,
}

/// A view that fits the schema.
pub(crate) struct Fitting<'a> {
    plot: Plot,
    fields: Fields<'a>,
    links: LinkNames,
    formulas: BTreeMap<String, String>,
}

impl<'a> Fitting<'a> {
    /// Finds the fields of a new view. A view that is there already must have the same ones, see
    /// [`Self::again`].
    pub(crate) fn new(catalog: &'a Catalog, draft: &Draft) -> Result<Self, Trouble> {
        Self::with(catalog, draft, None)
    }

    /// Fails when the schema has another formula or another name for a linked record than the owner saw.
    pub(crate) fn again(
        catalog: &'a Catalog,
        draft: &Draft,
        confirmed: &Confirmed,
    ) -> Result<Self, Trouble> {
        let own = Self::with(catalog, draft, Some(&confirmed.links))?;
        if own.links != confirmed.links || own.formulas != confirmed.formulas {
            let text = "a computed field or the name of a linked record is not the one that you saw \
                        in the preview. Look at the view again and publish it";
            return Err(Trouble::Refused(text.into()));
        }
        Ok(own)
    }

    fn with(
        catalog: &'a Catalog,
        draft: &Draft,
        links: Option<&LinkNames>,
    ) -> Result<Self, Trouble> {
        let plot = draft.plot()?;
        let mut fields = Fields::of_collection(catalog, &draft.collection)?;
        if let Some(links) = links {
            fields = fields.with_names(links.clone());
        }
        check(&plot, &fields)?;
        let links = link_names(&plot, &fields)?;
        let fields = fields.with_names(links.clone());
        // Without `..`, a new part of a plot cannot be forgotten here.
        let Plot { source: _, kind, x, bucket: _, split, measure, order: _, limit: _ } = &plot;
        let y = if let Kind::Scatter { y } = kind { Some(y.as_str()) } else { None };
        let uses = [x.as_deref(), split.as_deref(), y, measure.field()];
        let computed = &catalog.collection(&draft.collection)?.computed;
        // A path over a link cannot end at a computed field, so only whole paths count.
        let computed = computed.iter().filter(|field| uses.contains(&Some(field.name.as_str())));
        let formulas = computed.map(|field| (field.name.clone(), field.expression.clone()));
        let formulas = formulas.collect();
        Ok(Self { plot, fields, links, formulas })
    }

    /// Reads the numbers. A group has its name only when it is one of `known`, or with `None` always.
    pub(crate) fn read(
        &self,
        snapshot: &Snapshot,
        draft: &Draft,
        known: Option<&GroupNames>,
        limits: &Limits,
    ) -> Result<Reading, Trouble> {
        let options = QueryOptions {
            max_rows: MAX_ROWS,
            max_memory: limits.memory,
            timeout: Some(TIME),
            started: Some(Instant::now()),
            can_read_history: false,
            cancel: Some(Arc::clone(&limits.stop)),
            ..QueryOptions::default()
        };
        let (plot, fields) = (&self.plot, &self.fields);
        let first = first_query(plot, fields)?;
        let first = first.map(|text| snapshot.query(&text, &options)).transpose()?;
        let answer = snapshot.query(&counted_query(plot, fields, first.as_ref())?, &options)?;
        let draw = |names: &_| shape_of_known_groups(plot, fields, first.as_ref(), &answer, names);
        // What the owner sees in a preview now. A name less makes Other larger, and Other can then
        // take the place of one more name. So this ends when the plot shows all names that it may.
        let mut seen = shape_of_large_groups(plot, fields, first.as_ref(), &answer)?;
        let mut names = keys(&seen.names());
        loop {
            seen = draw(&names)?;
            let shown = keys(&seen.names());
            if shown == names {
                break;
            }
            names = shown;
        }
        let new_names = known.map_or(0, |known| {
            names.iter().zip(known).map(|(names, known)| names.difference(known).count()).sum()
        });
        let mut shape = known.map_or(Ok(seen), draw)?;
        shape.title = short_name(&draft.title);
        shape.keep_shown_digits();
        if !draft.is_exact {
            shape.round(plot.measure == Measure::Count);
        }
        Ok(Reading { shape, names, new_names })
    }
}

/// The numbers of a view.
pub(crate) struct Reading {
    shape: Shape,
    /// The names that a preview shows, and no other one.
    names: GroupNames,
    /// Those that the owner did not confirm.
    pub new_names: usize,
}

impl Reading {
    /// The page for readers.
    pub(crate) fn page(&self, draft: &Draft, made: Timestamp) -> Result<String, Trouble> {
        let made = made.to_string();
        let (day, time) =
            (made.get(..10).unwrap_or_default(), made.get(11..16).unwrap_or_default());
        let refresh = draft.refresh()?.to_lowercase();
        let note = format!(
            "Numbers from {day} {time} UTC. New numbers: {refresh}. Small and new groups are in \
             Other, or they are not here."
        );
        Ok(live_page(&self.shape, &note, draft.refresh_minutes)?)
    }

    /// The same numbers for the owner.
    pub(crate) fn preview(self, draft: &Draft, fitting: Fitting<'_>) -> Result<Preview, Trouble> {
        // The owner learns here that the page would be too large.
        self.page(draft, Timestamp::now())?;
        let table = self.shape.table(Numbers::Shown);
        let row = |row: &Vec<_>| {
            let cells = row.iter().zip(&table.columns);
            cells
                .map(|(value, column): (&lobster_core::Value<'_>, _)| value.show(&column.ty))
                .collect()
        };
        let names = self.shape.names().into_iter().flatten().map(|(_, label)| label.to_owned());
        let Fitting { links, formulas, .. } = fitting;
        let confirmed = Confirmed { groups: self.names, links, formulas };
        confirmed.check_size()?;
        Ok(Preview {
            names: names.collect(),
            columns: table.columns.iter().map(|column| column.name.clone()).collect(),
            rows: table.rows.iter().take(SAMPLE).map(row).collect(),
            count: table.rows.len(),
            rounding: self.shape.rounding_rule(),
            warning: draft.warning().map(str::to_owned),
            confirmed,
        })
    }
}

impl Confirmed {
    pub(crate) fn check_size(&self) -> anyhow::Result<()> {
        let size = serde_json::to_vec(self)?.len();
        anyhow::ensure!(
            size <= MOST_CONFIRMED,
            "the names of the groups are too long for a live view"
        );
        Ok(())
    }
}

fn keys(names: &[Vec<(&str, &str)>; 2]) -> GroupNames {
    let keys = |names: &Vec<(&str, &str)>| -> BTreeSet<String> {
        names.iter().map(|(key, _)| (*key).to_owned()).collect()
    };
    names.each_ref().map(keys)
}
