//! Ordered iteration over `start <= key < end`, in both directions.

use std::sync::Arc;

use crate::btree::{MAX_DEPTH, child};
use crate::page::{Kind, Page, PageId};
use crate::pages::{Bytes, PageSource, read_value};
use crate::{Error, Result};

/// The order of a range scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// From the lowest key to the highest key.
    Forward,
    /// From the highest key to the lowest key.
    Reverse,
}

/// A range scan. Call [`Range::next_entry`] until it returns `None`.
pub struct Range<'t> {
    source: &'t dyn PageSource,
    direction: Direction,
    /// The path from the root. The last frame is a leaf.
    path: Vec<Frame>,
    /// The scan stops at this key: exclusive end (forward) or inclusive start (reverse).
    stop: Option<Vec<u8>>,
    /// The last key of the previous leaf. The next leaf must continue after it: in a damaged
    /// file, many branches can share a child, and the scan would repeat it without an end.
    last: Option<Vec<u8>>,
}

struct Frame {
    page: Arc<Page>,
    /// Forward: the next cell. Reverse: one more than the next cell.
    at: usize,
}

/// One key and its value. It borrows the page, so a scan makes no copies.
pub struct Entry<'r> {
    source: &'r dyn PageSource,
    page: &'r Arc<Page>,
    at: usize,
}

impl<'r> Entry<'r> {
    /// The key.
    pub fn key(&self) -> &'r [u8] {
        self.page.key(self.at)
    }

    /// Reads the value. A large value comes from overflow pages.
    pub fn value(&self) -> Result<Bytes> {
        read_value(self.source, Arc::clone(self.page), self.at)
    }
}

impl<'t> Range<'t> {
    pub(crate) fn new(
        source: &'t dyn PageSource,
        root: PageId,
        start: &[u8],
        end: Option<&[u8]>,
        direction: Direction,
    ) -> Result<Self> {
        let (seek, stop) = match direction {
            Direction::Forward => (Some(start), end),
            Direction::Reverse => (end, Some(start)),
        };
        let stop = stop.map(<[u8]>::to_vec);
        let mut range = Self { source, direction, path: Vec::new(), stop, last: None };
        if root != 0 {
            range.descend(root, seek)?;
        }
        Ok(range)
    }

    /// Goes down to a leaf. Without a key, it goes to the first edge in scan order.
    fn descend(&mut self, mut id: PageId, seek: Option<&[u8]>) -> Result<()> {
        while self.path.len() < MAX_DEPTH {
            let page = self.source.page(id)?;
            let reverse = self.direction == Direction::Reverse;
            if page.is(Kind::Leaf) {
                let at = match seek {
                    Some(key) => page.search(key).unwrap_or_else(|i| i),
                    None if reverse => page.count(),
                    None => 0,
                };
                self.path.push(Frame { page, at });
                return Ok(());
            }
            page.expect(Kind::Branch, id)?;
            let i = match seek {
                Some(key) => page.child_index(key),
                None if reverse => page.count().saturating_sub(1),
                None => 0,
            };
            id = child(&page, i, id)?;
            // The frame points past child `i` in scan order.
            self.path.push(Frame { page, at: if reverse { i } else { i + 1 } });
        }
        Err(Error::Corrupt("a tree is too deep".into()))
    }

    /// Leaves the last page of the path, and remembers the end of a leaf.
    fn leave(&mut self) {
        let Some(frame) = self.path.pop().filter(|f| f.page.is(Kind::Leaf)) else { return };
        let edge = match self.direction {
            Direction::Forward => frame.page.count().checked_sub(1),
            Direction::Reverse => (frame.page.count() > 0).then_some(0),
        };
        let last = self.last.get_or_insert_default();
        last.clear();
        last.extend_from_slice(edge.map_or(&[], |i| frame.page.key(i)));
    }

    fn check_order(&self) -> Result<()> {
        let (Some(last), Some(frame)) = (&self.last, self.path.last()) else { return Ok(()) };
        let page = &frame.page;
        let continues = match self.direction {
            Direction::Forward => page.count() > 0 && page.key(0) > last.as_slice(),
            Direction::Reverse => page.count() > 0 && page.key(page.count() - 1) < last.as_slice(),
        };
        if continues { Ok(()) } else { Err(Error::Corrupt("a tree repeats its keys".into())) }
    }

    /// Skips the entries of the range that are left in one page, and returns their number. It
    /// returns `None` at the end. It works in forward scans, and it reads no keys in a page
    /// that is completely in the range.
    pub fn skip_page(&mut self) -> Result<Option<u64>> {
        if self.next_entry()?.is_none() {
            return Ok(None);
        }
        let Some(frame) = self.path.last_mut() else { return Ok(None) };
        let count = frame.page.count();
        let end = match self.stop.as_deref() {
            Some(stop) if frame.page.key(count - 1) >= stop => {
                frame.page.search(stop).unwrap_or_else(|i| i)
            }
            _ => count,
        };
        // `next_entry` is one cell past the entry that it returned.
        let skipped = end.saturating_sub(frame.at) as u64 + 1;
        frame.at = end.max(frame.at);
        Ok(Some(skipped))
    }

    /// Returns the next entry, or `None` at the end of the range.
    pub fn next_entry(&mut self) -> Result<Option<Entry<'_>>> {
        loop {
            let Some(frame) = self.path.last_mut() else { return Ok(None) };
            let cell = match self.direction {
                Direction::Forward => (frame.at < frame.page.count()).then_some(frame.at),
                Direction::Reverse => frame.at.checked_sub(1),
            };
            let Some(cell) = cell else {
                self.leave();
                continue;
            };
            frame.at = match self.direction {
                Direction::Forward => cell + 1,
                Direction::Reverse => cell,
            };
            if frame.page.is(Kind::Leaf) {
                break;
            }
            let id = frame.page.child(cell);
            self.descend(id, None)?;
            self.check_order()?;
        }
        let Some(frame) = self.path.last() else { return Ok(None) };
        let at = match self.direction {
            Direction::Forward => frame.at - 1,
            Direction::Reverse => frame.at,
        };
        let key = frame.page.key(at);
        let done = self.stop.as_deref().is_some_and(|stop| match self.direction {
            Direction::Forward => key >= stop,
            Direction::Reverse => key < stop,
        });
        if done {
            self.path.clear();
            return Ok(None);
        }
        let frame = self.path.last().expect("the path has a leaf");
        Ok(Some(Entry { source: self.source, page: &frame.page, at }))
    }
}

/// Estimates the position of `key` in the tree, from 0.0 to 1.0, with one descent.
pub(crate) fn position(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<f64> {
    let (mut id, mut base, mut width) = (root, 0.0, 1.0);
    for _ in 0..MAX_DEPTH {
        let page = source.page(id)?;
        let count = page.count().max(1) as f64;
        if page.is(Kind::Leaf) {
            let at = page.search(key).unwrap_or_else(|i| i);
            return Ok(base + width * at as f64 / count);
        }
        page.expect(Kind::Branch, id)?;
        let i = page.child_index(key);
        base += width * i as f64 / count;
        width /= count;
        id = child(&page, i, id)?;
    }
    Err(Error::Corrupt("a tree is too deep".into()))
}
