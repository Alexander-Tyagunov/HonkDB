//! Ordered iteration over `start <= key < end`, in both directions.

use std::sync::Arc;

use crate::block;
use crate::btree::{MAX_DEPTH, child};
use crate::compact::{Block, floor};
use crate::layout::Layout;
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
    cells: Cells<'t>,
    /// The state for the compact layout, where one cell has many keys.
    ids: Option<Box<Ids>>,
}

/// The keys of one block, and the limits of the scan.
struct Ids {
    start: Vec<u8>,
    end: Option<Vec<u8>>,
    /// The value, and space for one id.
    key: Vec<u8>,
    ids: Vec<u64>,
    /// The ids that are in the range and still to come.
    rest: std::ops::Range<usize>,
    /// The range ends in this block.
    last: bool,
}

/// A scan of the cells in the leaves.
pub(crate) struct Cells<'t> {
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
    key: &'r [u8],
    /// The place of the value. A compact tree has no values.
    cell: Option<(&'r dyn PageSource, &'r Arc<Page>, usize)>,
}

impl<'r> Entry<'r> {
    /// The key.
    pub fn key(&self) -> &'r [u8] {
        self.key
    }

    /// Borrows the value from its page. A large value is not in the page and gives `None`.
    pub fn short_value(&self) -> Option<&'r [u8]> {
        let (_, page, at) = self.cell?;
        let (start, len, overflow) = page.value_span(at);
        if overflow { None } else { page.bytes().get(start..start + len) }
    }

    /// Reads the value. A large value comes from overflow pages.
    pub fn value(&self) -> Result<Bytes> {
        match self.cell {
            Some((source, page, at)) => read_value(source, Arc::clone(page), at),
            None => Ok(Bytes::empty()),
        }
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
        let mut cells = Cells::new(source, root, seek, stop, direction)?;
        if cells.path.first().is_none_or(|frame| frame.page.layout() != Layout::Compact) {
            return Ok(Self { cells, ids: None });
        }
        // The block before `start` can have ids that are after it.
        match direction {
            Direction::Forward => cells.include_floor(root, start)?,
            Direction::Reverse => cells.stop = None,
        }
        let ids = Ids {
            start: start.to_vec(),
            end: end.map(<[u8]>::to_vec),
            key: Vec::new(),
            ids: Vec::new(),
            rest: 0..0,
            last: false,
        };
        Ok(Self { cells, ids: Some(Box::new(ids)) })
    }

    /// Returns the next entry, or `None` at the end of the range.
    pub fn next_entry(&mut self) -> Result<Option<Entry<'_>>> {
        let source = self.cells.source;
        let direction = self.cells.direction;
        let Some(ids) = &mut self.ids else {
            let cell = self.cells.next_cell()?;
            return Ok(
                cell.map(|(page, at)| Entry { key: page.key(at), cell: Some((source, page, at)) })
            );
        };
        loop {
            let next = match direction {
                Direction::Forward => ids.rest.next(),
                Direction::Reverse => ids.rest.next_back(),
            };
            if let Some(i) = next {
                let at = ids.key.len() - block::ID;
                ids.key[at..].copy_from_slice(&ids.ids[i].to_be_bytes());
                return Ok(Some(Entry { key: &ids.key, cell: None }));
            }
            if ids.last {
                return Ok(None);
            }
            let Some((page, at)) = self.cells.next_cell()? else { return Ok(None) };
            ids.load(&Block::new(Arc::clone(page), at)?, direction);
        }
    }
}

impl Ids {
    fn load(&mut self, block: &Block, direction: Direction) {
        let value = block.value();
        self.ids.clear();
        block.decode(&mut self.ids);
        let len = self.ids.len();
        let from = block::count_before(value, &self.ids, &self.start);
        let to = self.end.as_ref().map_or(len, |end| block::count_before(value, &self.ids, end));
        self.rest = from..to;
        self.last = match direction {
            Direction::Forward => to < len,
            Direction::Reverse => from > 0,
        };
        self.key.clear();
        self.key.extend_from_slice(value);
        self.key.extend_from_slice(&[0; block::ID]);
    }
}

impl<'t> Cells<'t> {
    /// Forward from `seek` to before `stop`, or in reverse from before `seek` to `stop`.
    pub(crate) fn new(
        source: &'t dyn PageSource,
        root: PageId,
        seek: Option<&[u8]>,
        stop: Option<&[u8]>,
        direction: Direction,
    ) -> Result<Self> {
        let stop = stop.map(<[u8]>::to_vec);
        let mut cells = Self { source, direction, path: Vec::new(), stop, last: None };
        if root != 0 {
            cells.descend(root, seek)?;
        }
        Ok(cells)
    }

    /// Moves a new forward scan from `key` to the last cell that is not after it.
    fn include_floor(&mut self, root: PageId, key: &[u8]) -> Result<()> {
        let Some(frame) = self.path.last_mut() else { return Ok(()) };
        if frame.at < frame.page.count() && frame.page.key(frame.at) == key {
            return Ok(());
        }
        if frame.at > 0 {
            frame.at -= 1;
        } else if let Some(block) = floor(self.source, root, key)? {
            self.path.clear();
            self.descend(root, Some(block.key()))?;
        }
        Ok(())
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

    /// Goes to the end of the current page, or to the end of the range when it is in this page. Returns
    /// the number of cells that it passes. It is for forward scans, and it compares at most a few keys.
    pub(crate) fn skip_page(&mut self) -> u64 {
        let Some(frame) = self.path.last_mut() else { return 0 };
        let count = frame.page.count();
        let end = match self.stop.as_deref() {
            Some(stop) if frame.page.key(count - 1) >= stop => {
                frame.page.search(stop).unwrap_or_else(|i| i)
            }
            _ => count,
        };
        let skipped = end.saturating_sub(frame.at);
        frame.at = end.max(frame.at);
        skipped as u64
    }

    /// Returns the page and the position of the next cell.
    pub(crate) fn next_cell(&mut self) -> Result<Option<(&Arc<Page>, usize)>> {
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
        Ok(Some((&frame.page, at)))
    }
}
