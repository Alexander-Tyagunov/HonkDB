//! The settings of a plot as JSON, the same in the web app, in a frame and in a live view.

use lobster_plot::settings::{
    BUCKETS, KINDS, ORDERS, POINTS, find, kind_name, measure_name, name_of,
};
use lobster_plot::{Kind, Measure, Plot, Source};
use serde::{Deserialize, Serialize};

/// All settings of a [`Plot`] except its source.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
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

impl Settings {
    /// The settings of a plot.
    pub fn of(plot: &Plot) -> Self {
        let (kind, y) = kind_name(&plot.kind);
        Self {
            kind: kind.to_owned(),
            x: plot.x.clone(),
            y: y.map(str::to_owned),
            bucket: plot.bucket.map(|bucket| name_of(&BUCKETS, &bucket).to_owned()),
            split: plot.split.clone(),
            measure: measure_name(&plot.measure).to_owned(),
            field: plot.measure.field().map(str::to_owned),
            order: name_of(&ORDERS, &plot.order).to_owned(),
            limit: plot.limit,
        }
    }

    /// The plot, or `None` for a setting that does not exist. `lobster-plot` checks each name against
    /// the schema.
    pub fn plot(self, source: Source) -> Option<Plot> {
        let kind = match self.y {
            Some(y) if self.kind == POINTS => Kind::Scatter { y },
            None => find(&KINDS, &self.kind)?,
            Some(_) => return None,
        };
        let measure = match (self.measure.as_str(), self.field) {
            ("count", None) => Measure::Count,
            ("sum", Some(field)) => Measure::Sum(field),
            ("avg", Some(field)) => Measure::Avg(field),
            ("min", Some(field)) => Measure::Min(field),
            ("max", Some(field)) => Measure::Max(field),
            _ => return None,
        };
        let bucket = match self.bucket {
            Some(name) => Some(find(&BUCKETS, &name)?),
            None => None,
        };
        let order = find(&ORDERS, &self.order)?;
        let (x, split, limit) = (self.x, self.split, self.limit);
        Some(Plot { source, kind, x, bucket, split, measure, order, limit })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use lobster_plot::{Bucket, Order};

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
            assert_eq!(settings.plot(source()), Some(plot), "{text}");
        }
    }
}
