//! The difference between two public documents, by the ids of their blocks.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value as Json, json};

use crate::render::PublicBlock;

/// The most blocks in each list of the answer.
const MAX_SHOWN: usize = 50;

/// Lists the blocks that are new, gone, changed and moved. Each list has at most 50 ids, and `count`
/// has the complete numbers.
///
/// Blocks that stay in their slot can change their order. The longest part that keeps its order does
/// not count as moved, so one moved block is one id and not all blocks after it.
pub(crate) fn between(old: &[PublicBlock], new: &[PublicBlock]) -> Json {
    let before: HashMap<u64, &PublicBlock> = old.iter().map(|block| (block.id, block)).collect();
    let now: HashSet<u64> = new.iter().map(|block| block.id).collect();
    let (mut added, mut changed, mut moved) = (Vec::new(), Vec::new(), Vec::new());
    // For each slot of now: the positions in the old document of the blocks that were there before.
    let position: HashMap<u64, usize> = old.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
    let mut kept: HashMap<_, Vec<(usize, u64)>> = HashMap::new();
    for block in new {
        let Some(was) = before.get(&block.id) else {
            added.push(block.id);
            continue;
        };
        if was.settings != block.settings || was.kind != block.kind {
            changed.push(block.id);
        }
        if (was.parent, &was.slot) == (block.parent, &block.slot) {
            let place = (block.parent, block.slot.as_deref());
            kept.entry(place).or_default().push((position[&block.id], block.id));
        } else {
            moved.push(block.id);
        }
    }
    for list in kept.values() {
        let stays = in_order(list);
        moved.extend(list.iter().map(|(_, id)| *id).filter(|id| !stays.contains(id)));
    }
    moved.sort_unstable();
    let removed: Vec<u64> = old.iter().map(|b| b.id).filter(|id| !now.contains(id)).collect();
    let mut out = json!({ "count": {} });
    for (name, ids) in
        [("new", added), ("removed", removed), ("changed", changed), ("moved", moved)]
    {
        if !ids.is_empty() {
            out["count"][name] = ids.len().into();
            out[name] = ids.into_iter().take(MAX_SHOWN).collect();
        }
    }
    out
}

/// The values that are different in the blocks of both documents, with the value before and now. It
/// stops at `room` bytes, and `left_out` has the number of the other blocks.
pub(crate) fn settings(old: &[PublicBlock], new: &[PublicBlock], room: usize) -> Json {
    let before: HashMap<u64, &PublicBlock> = old.iter().map(|block| (block.id, block)).collect();
    let (mut out, mut size, mut left_out) = (Map::new(), 0, 0);
    for block in new {
        let Some(was) = before.get(&block.id).filter(|was| was.settings != block.settings) else {
            continue;
        };
        let mut lines = Map::new();
        let gone = was.settings.keys().filter(|name| !block.settings.contains_key(*name));
        for name in block.settings.keys().chain(gone) {
            let (was, now) = (was.settings.get(name), block.settings.get(name));
            if was != now {
                lines.insert(name.clone(), json!({ "before": was, "now": now }));
            }
        }
        let lines = Json::Object(lines);
        size += lines.to_string().len();
        if size > room {
            left_out += 1;
        } else {
            out.insert(block.id.to_string(), lines);
        }
    }
    if left_out > 0 {
        out.insert("left_out".to_owned(), left_out.into());
    }
    out.into()
}

/// The ids of a longest part whose positions only become larger, in O(n log n): `ends[k]` is the entry
/// with the smallest position that ends a part with k + 1 entries.
fn in_order(list: &[(usize, u64)]) -> HashSet<u64> {
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; list.len()];
    for (i, (position, _)) in list.iter().enumerate() {
        let k = ends.partition_point(|end| list[*end].0 < *position);
        before[i] = k.checked_sub(1).map(|k| ends[k]);
        if k == ends.len() {
            ends.push(i);
        } else {
            ends[k] = i;
        }
    }
    let mut ids = HashSet::with_capacity(ends.len());
    let mut next = ends.last().copied();
    while let Some(i) = next {
        ids.insert(list[i].1);
        next = before[i];
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: u64, parent: Option<u64>, text: &str) -> PublicBlock {
        let settings = [("t".to_owned(), text.into())].into_iter().collect();
        PublicBlock { id, kind: "x".into(), parent, slot: parent.map(|_| "s".into()), settings }
    }

    #[test]
    fn one_moved_block_is_one_change() {
        let page = |ids: &[u64]| -> Vec<_> {
            let children = ids.iter().map(|id| block(*id, Some(1), "a"));
            std::iter::once(block(1, None, "")).chain(children).collect()
        };
        let old = page(&[2, 3, 4, 5, 6]);
        assert_eq!(between(&old, &old), json!({ "count": {} }));
        let first = between(&old, &page(&[6, 2, 3, 4, 5]));
        assert_eq!(first, json!({ "count": { "moved": 1 }, "moved": [6] }));
        let mut new = page(&[2, 7, 4, 5]);
        new[3] = block(4, Some(2), "b");
        let all = between(&old, &new);
        assert_eq!(all["count"], json!({ "new": 1, "removed": 2, "changed": 1, "moved": 1 }));
        assert_eq!(
            (&all["new"], &all["removed"], &all["moved"]),
            (&json!([7]), &json!([3, 6]), &json!([4]))
        );
    }
}
