//! Estimates the number of keys in a range without a scan.
//!
//! It follows both ends of the range down the tree. The pages between them are complete, and a few
//! of them on each level give the average number of cells. Subtrees with different numbers of keys
//! thus change the result only by the error of this sample. A short range gets its exact number.

use std::sync::Arc;

use crate::btree::{MAX_DEPTH, child};
use crate::page::{Kind, Page, PageId};
use crate::pages::PageSource;
use crate::{Error, Result};

/// The number of pages to read between the two ends on each level.
const SAMPLE: usize = 8;

/// Estimates the number of keys with `start <= key < end`.
pub(crate) fn keys(
    source: &dyn PageSource,
    root: PageId,
    start: &[u8],
    end: Option<&[u8]>,
) -> Result<f64> {
    if end.is_some_and(|end| end <= start) {
        return Ok(0.0);
    }
    // Below the page where the two paths part, `right` is the page with the end of the range.
    let (mut left, mut right) = (source.page(root)?, None::<Arc<Page>>);
    let mut between = 0.0;
    let mut sample: Vec<Arc<Page>> = Vec::new();
    for _ in 0..MAX_DEPTH {
        let average = match sample.len() {
            0 => 0.0,
            n => sample.iter().map(|page| page.count() as f64).sum::<f64>() / n as f64,
        };
        let last = right.as_ref().unwrap_or(&left);
        if left.is(Kind::Leaf) {
            for page in sample.iter().chain(&right) {
                page.expect(Kind::Leaf, root)?;
            }
            let from = left.search(start).unwrap_or_else(|i| i);
            let to = end.map_or(last.count(), |end| last.search(end).unwrap_or_else(|i| i));
            let edges = match right {
                Some(_) => left.count() - from + to,
                None => to.saturating_sub(from),
            };
            return Ok(edges as f64 + between * average);
        }
        for page in sample.iter().chain(&right).chain([&left]) {
            page.expect(Kind::Branch, root)?;
        }
        let from = left.child_index(start);
        let to = end.map_or(last.count().saturating_sub(1), |end| last.child_index(end));
        let mut inner: Vec<PageId> = Vec::new();
        let ids = |page: &Page, range: std::ops::Range<usize>| -> Vec<PageId> {
            range.map(|i| page.child(i)).collect()
        };
        match &right {
            Some(right) => {
                inner.extend(ids(&left, from + 1..left.count()));
                inner.extend(ids(right, 0..to));
            }
            None => inner.extend(ids(&left, from + 1..to)),
        }
        between = inner.len() as f64 + between * average;
        for page in &sample {
            inner.extend(ids(page, 0..page.count()));
        }
        let next = child(&left, from, root)?;
        let end_page = child(last, to, root)?;
        right = (right.is_some() || to > from).then(|| source.page(end_page)).transpose()?;
        left = source.page(next)?;
        // The middle of each of `SAMPLE` equal parts, or all pages.
        let parts = inner.len().min(SAMPLE);
        let picked = (0..parts).map(|i| inner[(2 * i + 1) * inner.len() / (2 * parts)]);
        sample = picked.map(|id| source.page(id)).collect::<Result<_>>()?;
    }
    Err(Error::Corrupt("a tree is too deep".into()))
}
