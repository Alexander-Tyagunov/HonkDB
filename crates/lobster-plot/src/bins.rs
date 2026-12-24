//! The steps of a histogram.

use lobster_core::{InputError, Type};

use crate::{Amount, Result};

/// The most steps. One more is possible, because the first step starts at a round number.
const BINS: i128 = 20;
/// One in units of 10^-9.
const ONE: i128 = 1_000_000_000;
/// A step of a larger number has no exact text in a query.
const LARGEST: i128 = 1_000_000_000_000_000 * ONE;

/// Steps of equal size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bins {
    start: i128,
    step: i128,
    count: usize,
}

impl Bins {
    /// Round steps for all numbers from `low` to `high`.
    pub(crate) fn new(low: Amount, high: Amount, ty: &Type) -> Result<Self> {
        let too_large = || InputError::new("the numbers are too large for a histogram");
        let small = |amount: Amount| amount.units().filter(|units| units.abs() <= LARGEST);
        let low = small(low).ok_or_else(too_large)?;
        let high = small(high).ok_or_else(too_large)?;
        if low > high {
            return Err(InputError::new("the lowest number is above the highest one"));
        }
        // A step with a part of a whole number would leave gaps between the bars.
        let least = if *ty == Type::Int { ONE } else { 1 };
        let mut power = if low == high { ONE } else { least };
        let step = loop {
            let steps = [power, power * 2, power * 5];
            if let Some(step) = steps.into_iter().find(|step| (high - low) / step < BINS) {
                break step;
            }
            // The range is at most 2 * LARGEST, so the power stays far below the end of i128.
            power *= 10;
        };
        let start = low.div_euclid(step) * step;
        let count = usize::try_from((high - start) / step + 1).map_err(|_| too_large())?;
        Ok(Self { start, step, count })
    }

    /// The number of steps.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Only the steps of `range`, for a plot that does not show the others.
    pub(crate) fn part(&self, range: std::ops::Range<usize>) -> Self {
        let start = self.start + self.step * range.start as i128;
        Self { start, count: range.len(), ..*self }
    }

    /// The start of step `i`, which is also the end of the step before it.
    pub fn edge(&self, i: usize) -> Amount {
        Amount::from_units(self.start + self.step * i.min(self.count) as i128)
    }

    /// The step of a number, as an expression. The language rounds a half away from zero.
    pub(crate) fn expression(&self, path: &str) -> String {
        let text = |units: i128| Amount::from_units(units).value().to_string();
        let (start, step) = (text(self.start), text(self.step));
        format!("round(({path} - ({start})) / {step} - 0.5, 0)")
    }

    /// The position of a step in an answer.
    pub(crate) fn position(&self, step: Amount) -> Option<usize> {
        // The start itself gives -0.5, which becomes -1. A float can round up to the end.
        let step = step.units()?.div_euclid(ONE);
        if !(-1..=self.count as i128).contains(&step) {
            return None;
        }
        usize::try_from(step.max(0)).ok().map(|step| step.min(self.count - 1))
    }
}
