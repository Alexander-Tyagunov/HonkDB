//! What a person reads at the pointer.

use lobster_core::Type;

use crate::{Amount, Shape, Spot, scale};

/// The numbers of one place of a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    /// The group. A point of a scatter plot has none.
    pub group: Option<String>,
    /// One for each number.
    pub values: Vec<TipValue>,
}

/// One number at the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TipValue {
    /// All digits, and the part of the whole when the kind has one.
    pub text: String,
    /// The name of the series, or of the axis.
    pub name: Option<String>,
    /// The position of the series, for its color. Only a tip with more than one series has it.
    pub series: Option<usize>,
}

impl Shape {
    /// The numbers of a place, with all their digits. A tip is only for a screen, so its caller is
    /// a person who can read the data.
    pub fn tip(&self, spot: &Spot) -> Tip {
        if let Some((x, y)) = self.points.get(spot.group) {
            let value = |name: &str, amount, ty| TipValue {
                text: digits(Some(amount), ty),
                name: Some(name.to_owned()),
                series: None,
            };
            let x = value(&self.x_name, *x, &self.x_type);
            let y = value(&self.value_name, *y, &self.value_type);
            return Tip { group: None, values: vec![x, y] };
        }
        let group = self.groups.get(spot.group).map_or(&self.value_name, |group| &group.label);
        let one = spot.series.or((self.series.len() == 1).then_some(0));
        let shown = self.series.iter().enumerate().filter(|(i, _)| one.is_none_or(|one| one == *i));
        let values = shown.map(|(i, series)| {
            let amount = series.values.get(spot.group).copied().flatten();
            let part = self.part(spot.group, i);
            let part = part.map(|part| format!(" ({:.1}%)", part * 100.0)).unwrap_or_default();
            TipValue {
                text: digits(amount, &self.value_type) + &part,
                name: series.group.as_ref().map(|group| group.label.clone()),
                series: one.is_none().then_some(i),
            }
        });
        Tip { group: Some(group.clone()), values: values.collect() }
    }
}

/// All digits of a number.
fn digits(amount: Option<Amount>, ty: &Type) -> String {
    match (amount, ty) {
        (None, _) => "No value".into(),
        (Some(amount), Type::Float) => scale::exact(amount.to_f64()),
        (Some(amount), ty) => scale::with_separators(&amount.show(ty)),
    }
}
