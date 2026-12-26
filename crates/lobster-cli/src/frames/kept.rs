//! What a frame keeps from the schema of its publishing.
//!
//! A computed field is a formula with a name, and a token that can write can change the formula. So a
//! frame keeps the text of each formula that it uses, and stops when the database has another one.
//!
//! The version of the schema comes from its content. A formula that changes and changes back between
//! two looks at the schema leaves no sign. So the queries of a frame never use the name of a computed
//! field in the database: [`Kept::source`] gives this name to the kept text.
//!
//! A formula uses only the fields of its own record, and no other computed field. A path over a link
//! cannot end at a computed field. So only the formulas of the first collection of a query count.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, anyhow, bail, ensure};
use lobster_core::{ID, stages, words};
use lobster_plot::{Kind, LinkNames, Plot, Source};
use serde::{Deserialize, Serialize};

use super::prepared::Shows;
use super::reader::Told;

/// The most bytes of all formulas of a frame. Its definition has them, and has a limit too.
const MOST_FORMULAS: usize = 16 << 10;

/// Computed fields and their texts.
pub type Formulas = BTreeMap<String, String>;

/// It is a part of the definition of a frame.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    /// The fields that name linked records.
    pub names: LinkNames,
    pub formulas: Formulas,
}

/// The text before the stages of the frame, and the words that can be a field of its collection.
struct Uses {
    text: String,
    collection: String,
    /// Also words that are no field. So a frame can stop too often, and never too seldom.
    words: BTreeSet<String>,
}

impl Uses {
    fn of(shows: &Shows) -> Result<Self> {
        let (source, paths) = match shows {
            Shows::Plot { .. } => {
                let plot = shows.plot()?.context("this is not a plot")?;
                // Without `..`, a new part of a plot cannot be forgotten here.
                let Plot { source, kind, x, bucket: _, split, measure, order: _, limit: _ } = plot;
                let y = if let Kind::Scatter { y } = kind { Some(y) } else { None };
                let value = measure.field().map(str::to_owned);
                (source, vec![x, split, y, value])
            }
            Shows::Records { collection, axes, color, layout: _ } => {
                let axes = axes.iter().cloned().map(Some);
                let paths = axes.chain([color.clone()]).collect();
                (Source::Collection(collection.clone()), paths)
            }
        };
        let (Source::Collection(text) | Source::Query(text)) = source;
        let mut words = words(&text)?;
        // The other names of a path are in other collections.
        let first = |path: &String| path.split('.').next().map(str::to_owned);
        words.extend(paths.iter().flatten().filter_map(first));
        let start = stages(&text)?.first().context("the query is empty")?.start;
        let end = |c: char| !c.is_alphanumeric() && c != '_';
        let collection = text[start..].split(end).next().unwrap_or_default().to_owned();
        Ok(Self { text, collection, words })
    }

    fn formulas(&self, told: &Told) -> Formulas {
        let mut all = told.formulas.get(&self.collection).cloned().unwrap_or_default();
        all.retain(|name, _| self.words.contains(name));
        all
    }
}

impl Kept {
    /// The formulas of today, for a new frame. Its names come later, with the plot.
    pub fn new(shows: &Shows, told: &Told) -> Result<Self> {
        let formulas = Uses::of(shows)?.formulas(told);
        let size: usize = formulas.iter().map(|(name, text)| name.len() + text.len()).sum();
        ensure!(size <= MOST_FORMULAS, "the computed fields of the frame are too long");
        Ok(Self { names: LinkNames::default(), formulas })
    }

    /// Fails when a computed field of the frame is not the published one. A new computed field with
    /// a name that the frame uses is an error too.
    pub fn check(&self, shows: &Shows, told: &Told) -> Result<()> {
        let now = Uses::of(shows)?.formulas(told);
        let is_other = |name: &&String| self.formulas.get(*name) != now.get(*name);
        let Some(name) = self.formulas.keys().chain(now.keys()).find(is_other) else {
            return Ok(());
        };
        bail!(
            "the computed field '{name}' has another formula than at the publishing, or is gone. The \
             frame shows nothing until the old formula is back, or until you publish the new one with \
             lobster frames change"
        )
    }

    /// The source of all queries, where each computed field is the kept text. Returns `None` when
    /// the frame uses none.
    pub fn source(&self, shows: &Shows, told: &Told) -> Result<Option<String>> {
        if self.formulas.is_empty() {
            return Ok(None);
        }
        let Uses { text, collection, words } = Uses::of(shows)?;
        // `has` works only before the first `select`.
        ensure!(
            !words.iter().any(|word| word.eq_ignore_ascii_case("has")),
            "a frame cannot use has() together with a computed field. Write the formula into the \
             query in place of the name of the field"
        );
        let mut parts = told.schema.collections.iter();
        let part = parts.find(|part| part.name == collection);
        let part = part.ok_or_else(|| anyhow!("the role cannot read {collection}"))?;
        let mut columns = vec![ID.to_owned()];
        let fields = part.fields.iter().map(|field| &field.name);
        columns.extend(fields.filter(|name| words.contains(*name)).cloned());
        // A line break ends a comment in the formula.
        columns.extend(self.formulas.iter().map(|(name, text)| format!("{name} = ({text}\n)")));
        let end = stages(&text)?.first().map_or(0, |first| first.end);
        Ok(Some(format!("{}\n| select {}{}", &text[..end], columns.join(", "), &text[end..])))
    }
}
