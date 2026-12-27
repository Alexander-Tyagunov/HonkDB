//! A block of the compact layout: the sorted ids of one value.
//!
//! The first block of a value has the value as its key. Each later block has the value and then an
//! id: its own ids are not lower, and the ids of the block before it are lower. No value is the
//! start of another value, so the blocks have the same order as the keys that they stand for.
//!
//! A block is a mark (1 for the first block of a value, 0 for a later one), the number of ids as
//! u16, the first id as a varint, and the difference to the id before for each other id.

use crate::layout::Sum;
use crate::page::MAX_KEY_LEN;

/// A block has at most this size. A change writes the complete block again, so a larger block
/// makes changes slower, and a smaller one repeats the value more often.
const MAX_BLOCK: usize = 500;
/// The largest cell of the compact layout, with its slot. Three such cells fit in a page.
pub(crate) const MAX_COMPACT_CELL: usize = 1040;
/// The mark and the number of ids.
const HEADER: usize = 3;
/// The largest varint of 64 bits.
const MAX_VARINT: usize = 10;
/// The header and the slot of a leaf cell.
const CELL: usize = 6 + 2;
pub(crate) const ID: usize = 8;

const _: () = assert!(MAX_KEY_LEN + CELL + HEADER + MAX_VARINT <= MAX_COMPACT_CELL);

/// Splits a complete key into its value and its id.
pub(crate) fn split(key: &[u8]) -> Option<(&[u8], u64)> {
    key.split_last_chunk().map(|(value, id)| (value, u64::from_be_bytes(*id)))
}

pub(crate) fn join(value: &[u8], id: u64) -> Vec<u8> {
    [value, &id.to_be_bytes()].concat()
}

pub(crate) fn is_first(block: &[u8]) -> bool {
    block[0] == 1
}

/// The value of a block with this key.
pub(crate) fn value<'k>(key: &'k [u8], block: &[u8]) -> &'k [u8] {
    if is_first(block) { key } else { &key[..key.len() - ID] }
}

pub(crate) fn sum(block: &[u8]) -> Sum {
    Sum {
        keys: i64::from(u16::from_le_bytes([block[1], block[2]])),
        values: i64::from(is_first(block)),
    }
}

/// Adds the ids of a block to `out`.
pub(crate) fn decode(block: &[u8], out: &mut Vec<u64>) {
    let (mut id, mut more, mut shift) = (0u64, 0u64, 0);
    for byte in &block[HEADER..] {
        more |= u64::from(byte & 0x7F) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            id += more;
            out.push(id);
            (more, shift) = (0, 0);
        }
    }
}

/// Checks a block from a file. The other functions depend on this: without it, a prepared file
/// can stop the program.
pub(crate) fn is_valid(key: &[u8], block: &[u8]) -> bool {
    let [mark @ (0 | 1), low, high, ids @ ..] = block else { return false };
    let limit = match mark {
        1 if key.len() + ID <= MAX_KEY_LEN => 0,
        0 => match split(key) {
            Some((_, limit)) => limit,
            None => return false,
        },
        _ => return false,
    };
    let (mut id, mut more, mut shift, mut count) = (0u64, 0u64, 0, 0u16);
    for byte in ids {
        let part = u64::from(byte & 0x7F);
        // The tenth byte has only one bit left.
        if shift > 63 || (shift == 63 && part > 1) {
            return false;
        }
        more |= part << shift;
        shift += 7;
        if byte & 0x80 != 0 {
            continue;
        }
        // A zero at the end makes a number longer than necessary, and the size then has no limit.
        let shortest = shift == 7 || part != 0;
        let follows = count == 0 || more > 0;
        let (Some(next), true) = (id.checked_add(more), shortest && follows) else { return false };
        if count == 0 && next < limit {
            return false;
        }
        (id, more, shift, count) = (next, 0, 0, count + 1);
    }
    shift == 0 && count > 0 && count == u16::from_le_bytes([*low, *high])
}

/// How many of the keys `value + id` are before `limit`. The ids are sorted.
pub(crate) fn count_before(value: &[u8], ids: &[u64], limit: &[u8]) -> usize {
    let Some(rest) = limit.strip_prefix(value) else {
        return if value < limit { ids.len() } else { 0 };
    };
    // Compare the ids as numbers. A short rest is before each id that starts with it.
    let mut bytes = [0; ID];
    let len = rest.len().min(ID);
    bytes[..len].copy_from_slice(&rest[..len]);
    let id = u64::from_be_bytes(bytes);
    ids.partition_point(|n| *n < id || (*n == id && rest.len() > ID))
}

/// Whether a block is so small that it should join the next one.
pub(crate) fn is_small(ids: &[u64]) -> bool {
    ids.len() < MAX_BLOCK / 4 && size(ids) < MAX_BLOCK / 4
}

/// The size of the differences.
fn size(ids: &[u64]) -> usize {
    let mut last = 0;
    ids.iter().map(|id| varint_len(id - std::mem::replace(&mut last, *id))).sum()
}

fn varint_len(n: u64) -> usize {
    (64 - (n | 1).leading_zeros() as usize).div_ceil(7)
}

/// Writes ids into as many blocks as they need, and gives each block with its first id.
///
/// With `fill`, each block is full: more ids come after the last one, as in a load. Without it, the
/// blocks have about the same size, so each has space for more.
pub(crate) fn encode(value: &[u8], ids: &[u64], first: bool, fill: bool) -> Vec<(u64, Vec<u8>)> {
    let max = MAX_BLOCK.min(MAX_COMPACT_CELL - CELL - value.len() - ID);
    let size = size(ids);
    let limit = if fill || HEADER + size <= max {
        max
    } else {
        let blocks = size.div_ceil(max - HEADER - MAX_VARINT);
        max.min(HEADER + MAX_VARINT + size.div_ceil(blocks))
    };
    let mut blocks: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut last = 0;
    let mut count = 0u16;
    for id in ids {
        let full = blocks.last().is_none_or(|(_, b)| b.len() + varint_len(id - last) > limit);
        if full {
            let mark = u8::from(first && blocks.is_empty());
            blocks.push((*id, vec![mark, 0, 0]));
            (last, count) = (0, 0);
        }
        let Some((_, block)) = blocks.last_mut() else { continue };
        let mut more = id - last;
        while more >= 0x80 {
            block.push(more as u8 | 0x80);
            more >>= 7;
        }
        block.push(more as u8);
        count += 1;
        block[1..HEADER].copy_from_slice(&count.to_le_bytes());
        last = *id;
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(block: &[u8]) -> Vec<u64> {
        let mut ids = Vec::new();
        decode(block, &mut ids);
        ids
    }

    #[test]
    fn blocks_keep_all_ids() {
        let far = |n: u64| (0..n).map(|i| i * (u64::MAX / n)).collect::<Vec<_>>();
        let lists =
            [vec![0], vec![u64::MAX], vec![0, u64::MAX], (1..5000).collect(), far(3), far(900)];
        for ids in &lists {
            for (len, fill) in [(0, true), (0, false), (20, false), (992, true), (992, false)] {
                let value = vec![7; len];
                let blocks = encode(&value, ids, true, fill);
                let all: Vec<u64> = blocks.iter().flat_map(|(_, block)| decoded(block)).collect();
                assert_eq!(&all, ids);
                for (i, (id, block)) in blocks.iter().enumerate() {
                    let key = if i == 0 { value.clone() } else { join(&value, *id) };
                    assert!(is_valid(&key, block), "{len} {fill} block {i}");
                    assert_eq!((is_first(block), super::value(&key, block)), (i == 0, &value[..]));
                    assert!(key.len() + block.len() + CELL <= MAX_COMPACT_CELL);
                }
            }
        }
    }

    #[test]
    fn wrong_blocks_are_not_valid() {
        let later = 9u64.to_be_bytes();
        for (key, block) in [
            (&b"v"[..], &[][..]),
            (b"v", &[1, 0, 0]),
            (b"v", &[2, 1, 0, 5]),
            (b"v", &[1, 2, 0, 5]),
            (b"v", &[1, 1, 0, 5, 1]),
            // The same id two times.
            (b"v", &[1, 2, 0, 5, 0]),
            // A number that does not end, one with a zero at the end, and one above 64 bits.
            (b"v", &[1, 1, 0, 0x85]),
            (b"v", &[1, 1, 0, 0x85, 0]),
            (b"v", &[1, 1, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 2]),
            (b"v", &[1, 2, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1, 1]),
            // A later block without space for an id in its key, and one with a lower id.
            (b"v", &[0, 1, 0, 5]),
            (&later, &[0, 1, 0, 5]),
            (&[7; 993], &[1, 1, 0, 5]),
        ] {
            assert!(!is_valid(key, block), "{key:?} {block:?}");
        }
        assert!(is_valid(b"v", &[1, 1, 0, 5]) && is_valid(&later, &[0, 1, 0, 9]));
    }

    #[test]
    fn a_limit_can_have_any_length() {
        let ids = [0, 1, 255, 256, 1 << 56, u64::MAX];
        let mut limits = vec![vec![], b"a".to_vec(), b"v".to_vec(), b"v\0".to_vec(), b"w".to_vec()];
        for id in ids {
            limits.push(join(b"v", id));
            limits.push([join(b"v", id), vec![0]].concat());
            limits.push(join(b"v", id)[..5].to_vec());
        }
        for limit in limits {
            let expected = ids.iter().filter(|id| join(b"v", **id) < limit).count();
            assert_eq!(count_before(b"v", &ids, &limit), expected, "{limit:?}");
        }
    }
}
