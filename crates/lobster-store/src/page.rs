//! The 4 KiB page: common header, checksum, and the slotted layout of tree nodes.
//!
//! A tree node keeps a sorted array of `u16` slots after the header. Each slot
//! points to a cell. Cells grow from the end of the page to the start.

use crate::block::{self, MAX_COMPACT_CELL};
use crate::layout::{Layout, Sum};
use crate::{Error, Result, crc32c};

/// The size of each page in the file.
pub const PAGE_SIZE: usize = 4096;
pub(crate) const HEADER: usize = 24;
/// The bytes that are available for slots and cells, or for chain payload.
pub(crate) const CAPACITY: usize = PAGE_SIZE - HEADER;
/// The largest cell of the other layouts, with its slot. Three cells always fit in a page, also with
/// [`MAX_RESERVED`], which makes each split legal.
pub(crate) const MAX_CELL: usize = CAPACITY / 4;
/// The most bytes at the end of a page that a storage can keep for itself.
pub(crate) const MAX_RESERVED: usize = 64;
const SLOT: usize = 2;
const LEAF_CELL_HEADER: usize = 6;
/// The longest key, in bytes.
pub const MAX_KEY_LEN: usize = 1000;
const OVERFLOW_BIT: u32 = 1 << 31;

const _: () = assert!(MAX_KEY_LEN + Layout::Counted.branch_header() + SLOT <= MAX_CELL);
const _: () = assert!(MAX_KEY_LEN + Layout::Compact.branch_header() + SLOT <= MAX_COMPACT_CELL);
const _: () = assert!(MAX_COMPACT_CELL <= (CAPACITY - MAX_RESERVED) / 3);
const _: () = assert!(MAX_CELL <= (CAPACITY - MAX_RESERVED) / 3);
const _: () = assert!(MAX_KEY_LEN + LEAF_CELL_HEADER + 8 + SLOT <= MAX_CELL);

pub(crate) type PageId = u64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Kind {
    Leaf = 1,
    Branch = 2,
    Overflow = 3,
    Freelist = 4,
    Meta = 5,
}

/// The value part of a leaf cell.
pub(crate) enum LeafValue<'a> {
    Inline(&'a [u8]),
    Overflow { head: PageId, len: usize },
}

#[derive(Clone)]
pub(crate) struct Page([u8; PAGE_SIZE]);

impl Page {
    pub(crate) fn new(kind: Kind) -> Self {
        let mut page = Self([0; PAGE_SIZE]);
        page.0[4] = kind as u8;
        page.set_u16(16, PAGE_SIZE as u16);
        page
    }

    /// Makes an empty tree page, with `reserved` bytes at its end that no cell uses.
    pub(crate) fn node(kind: Kind, layout: Layout, reserved: usize) -> Self {
        let mut page = Self::new(kind);
        page.0[20] = reserved as u8;
        page.set_u16(16, page.end() as u16);
        page.0[5] = layout as u8;
        page
    }

    /// The position after the last cell of a tree page.
    fn end(&self) -> usize {
        PAGE_SIZE - self.reserved()
    }

    pub(crate) fn reserved(&self) -> usize {
        usize::from(self.0[20])
    }

    /// The bytes for slots and cells of this tree page.
    pub(crate) fn capacity(&self) -> usize {
        self.end() - HEADER
    }

    pub(crate) fn layout(&self) -> Layout {
        // `from_disk` refuses other numbers.
        Layout::from_byte(self.0[5]).unwrap_or(Layout::Plain)
    }

    /// Makes a page of a linked chain (overflow or freelist).
    pub(crate) fn chain(kind: Kind, payload: &[u8], next: PageId) -> Self {
        let mut page = Self::new(kind);
        page.set_u16(6, payload.len() as u16);
        page.set_u64(16, next);
        page.0[HEADER..HEADER + payload.len()].copy_from_slice(payload);
        page
    }

    /// Checks the checksum, the kind and, for tree nodes, the cells and the key order.
    ///
    /// A person can make a file with correct checksums and wrong content. Thus the other code
    /// depends on these checks, and not on the checksum.
    pub(crate) fn from_disk(bytes: [u8; PAGE_SIZE], id: PageId, reserved: usize) -> Result<Self> {
        let page = Self(bytes);
        // A fuzz test must reach the code after the checksum. An attacker can compute it.
        if !cfg!(fuzzing) && page.u32(0) != page.checksum(id) {
            return Err(Error::Corrupt(format!("page {id} has a bad checksum")));
        }
        let valid = match page.0[4] {
            1 | 2 => {
                Layout::from_byte(page.0[5]).is_some()
                    && page.reserved() == reserved
                    && page.cells_in_bounds()
                    && page.keys_in_order()
                    && page.blocks_are_valid()
            }
            3 | 4 => page.count() <= CAPACITY - reserved,
            5 => true,
            _ => false,
        };
        if valid { Ok(page) } else { Err(Error::Corrupt(format!("page {id} has a bad layout"))) }
    }

    /// Writes the transaction id and the checksum. Call this last, before the write to disk.
    pub(crate) fn seal(&mut self, id: PageId, txid: u64) {
        self.set_u64(8, txid);
        let crc = self.checksum(id);
        self.0[..4].copy_from_slice(&crc.to_le_bytes());
    }

    /// The page id is part of the checksum, so a page at the wrong place is found.
    fn checksum(&self, id: PageId) -> u32 {
        crc32c::update(crc32c::update(0, &id.to_le_bytes()), &self.0[4..])
    }

    pub(crate) fn bytes(&self) -> &[u8; PAGE_SIZE] {
        &self.0
    }

    pub(crate) fn is(&self, kind: Kind) -> bool {
        self.0[4] == kind as u8
    }

    pub(crate) fn expect(&self, kind: Kind, id: PageId) -> Result<()> {
        if self.is(kind) {
            return Ok(());
        }
        Err(Error::Corrupt(format!("page {id} is not a {kind:?} page")))
    }

    /// Checks that this is a page of a tree. Only such a page has cells.
    pub(crate) fn expect_node(&self, id: PageId) -> Result<()> {
        if self.is(Kind::Leaf) { Ok(()) } else { self.expect(Kind::Branch, id) }
    }

    pub(crate) fn txid(&self) -> u64 {
        self.u64(8)
    }

    pub(crate) fn payload(&self) -> &[u8] {
        &self.0[HEADER..HEADER + self.count()]
    }

    pub(crate) fn next(&self) -> PageId {
        self.u64(16)
    }

    pub(crate) fn body_mut(&mut self) -> &mut [u8] {
        &mut self.0[HEADER..]
    }

    pub(crate) fn body(&self) -> &[u8] {
        &self.0[HEADER..]
    }

    // Slotted node access. `from_disk` checked the slots and lengths.

    pub(crate) fn count(&self) -> usize {
        usize::from(self.u16(6))
    }

    pub(crate) fn used(&self) -> usize {
        self.count() * SLOT + (self.end() - self.heap_start()) - self.garbage()
    }

    pub(crate) fn key(&self, i: usize) -> &[u8] {
        let at = self.slot(i);
        let start = at + self.cell_header();
        &self.0[start..start + usize::from(self.u16(at))]
    }

    pub(crate) fn cell(&self, i: usize) -> &[u8] {
        let at = self.slot(i);
        &self.0[at..at + self.cell_len(at)]
    }

    pub(crate) fn child(&self, i: usize) -> PageId {
        self.u64(self.slot(i) + 2)
    }

    pub(crate) fn set_child(&mut self, i: usize, child: PageId, sum: Sum) {
        let at = self.slot(i) + 2;
        self.set_u64(at, child);
        if self.layout() != Layout::Plain {
            self.0[at + 8..at + 14].copy_from_slice(&u48(sum.keys));
        }
        if self.layout() == Layout::Compact {
            self.0[at + 14..at + 20].copy_from_slice(&u48(sum.values));
        }
    }

    /// What is in or below cell `i`. It is 0 in the plain layout, which has no counts.
    pub(crate) fn sum_of(&self, i: usize) -> Sum {
        let at = self.slot(i) + 10;
        match (self.layout(), self.is(Kind::Leaf)) {
            (Layout::Plain, _) => Sum::default(),
            (Layout::Counted, true) => Sum::ONE_KEY,
            (Layout::Counted, false) => Sum { keys: self.i48(at), values: 0 },
            (Layout::Compact, false) => Sum { keys: self.i48(at), values: self.i48(at + 6) },
            (Layout::Compact, true) => match self.value(i) {
                LeafValue::Inline(block) => block::sum(block),
                LeafValue::Overflow { .. } => Sum::default(),
            },
        }
    }

    /// What is in or below the first `n` cells, and in or below all of them.
    pub(crate) fn split_sum(&self, n: usize) -> (Sum, Sum) {
        if self.is(Kind::Leaf) && self.layout() == Layout::Counted {
            let keys = |cells: usize| Sum { keys: cells as i64, values: 0 };
            return (keys(n), keys(self.count()));
        }
        let sum = |cells: std::ops::Range<usize>| {
            cells.fold(Sum::default(), |sum, i| sum + self.sum_of(i))
        };
        let left = sum(0..n);
        (left, left + sum(n..self.count()))
    }

    /// What is in or below this page.
    pub(crate) fn sum(&self) -> Sum {
        self.split_sum(0).1
    }

    pub(crate) fn value(&self, i: usize) -> LeafValue<'_> {
        let (start, len, overflow) = self.value_span(i);
        if overflow {
            LeafValue::Overflow { head: self.u64(start), len }
        } else {
            LeafValue::Inline(&self.0[start..start + len])
        }
    }

    /// Returns the position, the length and the overflow flag of a value.
    pub(crate) fn value_span(&self, i: usize) -> (usize, usize, bool) {
        let at = self.slot(i);
        let raw = self.u32(at + 2);
        let start = at + LEAF_CELL_HEADER + usize::from(self.u16(at));
        (start, (raw & !OVERFLOW_BIT) as usize, raw & OVERFLOW_BIT != 0)
    }

    /// Finds `key`: `Ok` with its position, or `Err` with the position to insert it.
    pub(crate) fn search(&self, key: &[u8]) -> std::result::Result<usize, usize> {
        let (mut lo, mut hi) = (0, self.count());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.key(mid).cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Equal => return Ok(mid),
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        Err(lo)
    }

    /// Finds the child that covers `key`. The first child has no lower limit.
    pub(crate) fn child_index(&self, key: &[u8]) -> usize {
        match self.search(key) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// Inserts a cell. Returns `false`, with no change, when the page is full.
    pub(crate) fn insert_cell(&mut self, i: usize, cell: &[u8]) -> bool {
        if self.used() + cell.len() + SLOT > self.capacity() {
            return false;
        }
        let slots_end = HEADER + self.count() * SLOT;
        if self.heap_start() < slots_end + SLOT + cell.len() {
            self.compact();
        }
        let at = self.heap_start() - cell.len();
        self.0[at..at + cell.len()].copy_from_slice(cell);
        let slot = HEADER + i * SLOT;
        self.0.copy_within(slot..slots_end, slot + SLOT);
        self.set_u16(slot, at as u16);
        self.set_u16(6, self.count() as u16 + 1);
        self.set_u16(16, at as u16);
        true
    }

    pub(crate) fn remove_cell(&mut self, i: usize) {
        let at = self.slot(i);
        let garbage = self.garbage() + self.cell_len(at);
        let slot = HEADER + i * SLOT;
        let slots_end = HEADER + self.count() * SLOT;
        self.0.copy_within(slot + SLOT..slots_end, slot);
        self.set_u16(6, self.count() as u16 - 1);
        self.set_u16(18, garbage as u16);
    }

    fn compact(&mut self) {
        let old = self.clone();
        let mut at = self.end();
        for i in 0..old.count() {
            let cell = old.cell(i);
            at -= cell.len();
            self.0[at..at + cell.len()].copy_from_slice(cell);
            self.set_u16(HEADER + i * SLOT, at as u16);
        }
        self.set_u16(16, at as u16);
        self.set_u16(18, 0);
    }

    /// Fills all bytes that the content does not use with zeros. The cells of a tree page can move.
    ///
    /// This is the only place that does it, and each page goes through here before a write. Not
    /// `remove_cell`: in a prepared file, two cells can share bytes, and zeros in one of them would give
    /// the other one a new length.
    pub(crate) fn clear_unused(&mut self) {
        let unused = match self.0[4] {
            1 | 2 => {
                if self.garbage() > 0 {
                    self.compact();
                }
                HEADER + self.count() * SLOT..self.heap_start()
            }
            3 | 4 => HEADER + self.count()..PAGE_SIZE,
            _ => return,
        };
        self.0[unused].fill(0);
    }

    fn cell_header(&self) -> usize {
        if self.is(Kind::Leaf) { LEAF_CELL_HEADER } else { self.layout().branch_header() }
    }

    fn cell_len(&self, at: usize) -> usize {
        let key = usize::from(self.u16(at));
        if self.is(Kind::Branch) {
            return self.layout().branch_header() + key;
        }
        let raw = self.u32(at + 2);
        let value = if raw & OVERFLOW_BIT != 0 { 8 } else { raw as usize };
        LEAF_CELL_HEADER + key + value
    }

    fn cells_in_bounds(&self) -> bool {
        let heap = self.heap_start();
        // The writer never stores an empty node.
        if self.count() == 0 || HEADER + self.count() * SLOT > heap || heap > self.end() {
            return false;
        }
        let max = if self.layout() == Layout::Compact { MAX_COMPACT_CELL } else { MAX_CELL };
        let mut total = self.garbage();
        for i in 0..self.count() {
            let at = self.slot(i);
            if at < heap || at + self.cell_header() > self.end() {
                return false;
            }
            let len = self.cell_len(at);
            let key = usize::from(self.u16(at));
            if at + len > self.end() || len + SLOT > max || key > MAX_KEY_LEN {
                return false;
            }
            total += len;
        }
        // Shared cells would make a page grow when the writer moves its cells.
        total == self.end() - heap
    }

    /// In the compact layout, each value of a leaf is a list of ids.
    fn blocks_are_valid(&self) -> bool {
        if self.layout() != Layout::Compact || !self.is(Kind::Leaf) {
            return true;
        }
        (0..self.count()).all(|i| match self.value(i) {
            LeafValue::Inline(block) => block::is_valid(self.key(i), block),
            LeafValue::Overflow { .. } => false,
        })
    }

    /// The first key of a branch is not a limit, so it can be higher than the second one.
    fn keys_in_order(&self) -> bool {
        let first = usize::from(self.is(Kind::Branch));
        (first + 1..self.count()).all(|i| self.key(i - 1) < self.key(i))
    }

    fn slot(&self, i: usize) -> usize {
        usize::from(self.u16(HEADER + i * SLOT))
    }

    fn heap_start(&self) -> usize {
        usize::from(self.u16(16))
    }

    fn garbage(&self) -> usize {
        usize::from(self.u16(18))
    }

    fn i48(&self, at: usize) -> i64 {
        i64::from(self.u32(at)) | i64::from(self.u16(at + 4)) << 32
    }

    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }

    fn u32(&self, at: usize) -> u32 {
        read_u32(&self.0, at)
    }

    fn u64(&self, at: usize) -> u64 {
        read_u64(&self.0, at)
    }

    fn set_u16(&mut self, at: usize, v: u16) {
        self.0[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn set_u64(&mut self, at: usize, v: u64) {
        self.0[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
}

/// Reads a little-endian `u32`. The caller makes sure that the bytes exist.
pub(crate) fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| bytes[at + i]))
}

/// Reads a little-endian `u64`. The caller makes sure that the bytes exist.
pub(crate) fn read_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|i| bytes[at + i]))
}

/// No file has so many keys that a count needs more than 6 bytes.
fn u48(n: i64) -> [u8; 6] {
    let bytes = n.to_le_bytes();
    std::array::from_fn(|i| bytes[i])
}

/// Makes a branch cell. `sum` is what is below the child.
pub(crate) fn branch_cell(layout: Layout, key: &[u8], child: PageId, sum: Sum) -> Vec<u8> {
    let mut cell = Vec::with_capacity(layout.branch_header() + key.len());
    cell.extend_from_slice(&(key.len() as u16).to_le_bytes());
    cell.extend_from_slice(&child.to_le_bytes());
    if layout != Layout::Plain {
        cell.extend_from_slice(&u48(sum.keys));
    }
    if layout == Layout::Compact {
        cell.extend_from_slice(&u48(sum.values));
    }
    cell.extend_from_slice(key);
    cell
}

/// Returns `true` when a value must go to overflow pages.
pub(crate) fn needs_overflow(key: &[u8], value: &[u8]) -> bool {
    LEAF_CELL_HEADER + key.len() + value.len() + SLOT > MAX_CELL
}

/// Makes a leaf cell. With `overflow`, the cell keeps the head page and not the value.
pub(crate) fn leaf_cell(key: &[u8], value: &[u8], overflow: Option<PageId>) -> Vec<u8> {
    let head = overflow.map(PageId::to_le_bytes);
    let stored = head.as_ref().map_or(value, |h| h.as_slice());
    let flag = if overflow.is_some() { OVERFLOW_BIT } else { 0 };
    let mut cell = Vec::with_capacity(LEAF_CELL_HEADER + key.len() + stored.len());
    cell.extend_from_slice(&(key.len() as u16).to_le_bytes());
    cell.extend_from_slice(&(value.len() as u32 | flag).to_le_bytes());
    cell.extend_from_slice(key);
    cell.extend_from_slice(stored);
    cell
}

#[cfg(test)]
mod tests;
