//! A limit for the memory that a program asks for. HonkDB uses it on Windows, for the process that reads the
//! files of other people. Linux and macOS have such a limit in the system.
//!
//! **What it guarantees.** Let `used` be the counter, `live` the sum of the sizes of all blocks that the program
//! has, and `most` the limit. After [`Limit::set`] returned true, `live <= used <= most` holds at each moment.
//!
//! *Proof.* At the end of `set`, `used <= most`, or it returns false. Only `take` makes `used` larger. It does
//! this in one atomic step, and only when the new sum is not more than `most`. So `used <= most` stays, with any
//! number of threads. A new block takes its size before the system makes it, and gives its size back after the
//! system removed it, or did not make it. A block that changes its size can be there two times for a moment, the
//! old one and its copy. So it takes the complete new size first, and gives the old size back at the end. In each
//! step, `used` grows before `live` does, and `live` gets smaller before `used` does. So `live <= used` stays.
//!
//! **What it does not count:** what the system adds to each block, the program and its stacks, and memory that a
//! part of the program gets without the allocator of Rust.
//!
//! **Cost.** Each request has one or two atomic steps, and needs no memory.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The allocator of the system, with a limit. Without a call of [`set`](Self::set), it has no limit.
#[derive(Debug)]
pub struct Limit {
    used: AtomicUsize,
    most: AtomicUsize,
}

impl Limit {
    /// Without a limit.
    #[must_use]
    pub const fn new() -> Self {
        Self { used: AtomicUsize::new(0), most: AtomicUsize::new(usize::MAX) }
    }

    /// Sets the limit in bytes. Call it while the program has only one thread: another one could look at the
    /// earlier limit at this moment. False means that the program has more than this already.
    #[must_use]
    pub fn set(&self, most: usize) -> bool {
        self.most.store(most, Relaxed);
        self.used.load(Relaxed) <= most
    }

    /// The counter does not order other memory, so `Relaxed` is enough: all changes of one atomic value have one
    /// order that each thread sees.
    fn take(&self, size: usize) -> bool {
        let most = self.most.load(Relaxed);
        let add = |used: usize| used.checked_add(size).filter(|sum| *sum <= most);
        self.used.try_update(Relaxed, Relaxed, add).is_ok()
    }

    fn give_back(&self, size: usize) {
        self.used.fetch_sub(size, Relaxed);
    }

    /// Takes the size, makes the block, and gives the size back when there is no block.
    fn make(&self, size: usize, make: impl FnOnce() -> *mut u8) -> *mut u8 {
        if !self.take(size) {
            return null_mut();
        }
        let block = make();
        if block.is_null() {
            self.give_back(size);
        }
        block
    }
}

impl Default for Limit {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: each block comes from `System`, and each request goes to `System` with the same values. This code only
// counts, and says "no memory" with a null pointer, which the interface permits. It does not panic and asks for
// no memory itself.
unsafe impl GlobalAlloc for Limit {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller follows the rules of `alloc`, and these are the same for `System`.
        self.make(layout.size(), || unsafe { System.alloc(layout) })
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as in `alloc`.
        self.make(layout.size(), || unsafe { System.alloc_zeroed(layout) })
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the block is from `System`, with this layout, as the caller promises.
        unsafe { System.dealloc(block, layout) };
        self.give_back(layout.size());
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the block is from `System`, with this layout, and the caller promises a correct new size.
        let new = self.make(size, || unsafe { System.realloc(block, layout, size) });
        // Without a new block, the old one stays.
        if !new.is_null() {
            self.give_back(layout.size());
        }
        new
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failure must stop the test")]
mod tests {
    use super::*;
    use std::slice;
    use std::thread;

    /// Numbers that look random, the same in each run.
    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        usize::try_from(*state >> 33).unwrap()
    }

    /// Makes, changes and removes blocks. Each result must be the one of a slow, exact sum over all blocks.
    /// Each block keeps its bytes.
    fn work(limit: &Limit, seed: u64, most: Option<usize>) -> [usize; 2] {
        let (mut state, mut blocks) = (seed, Vec::<(*mut u8, Layout, u8)>::new());
        let mut answers = [0; 2];
        for step in 0..20_000 {
            let live = blocks.iter().map(|(_, layout, _)| layout.size()).sum::<usize>();
            let size = 1 + next(&mut state) % 5_000;
            let sign = u8::try_from(step % 251).unwrap();
            let at = next(&mut state) % (blocks.len() + 1);
            let is_change = at < blocks.len() && next(&mut state).is_multiple_of(3);
            let new = if is_change {
                let (block, layout, sign) = blocks[at];
                // SAFETY: the block is from this limit, and the new size is not zero.
                let new = unsafe { limit.realloc(block, layout, size) };
                if !new.is_null() {
                    blocks[at] =
                        (new, Layout::from_size_align(size, layout.align()).unwrap(), sign);
                }
                new
            } else if at < blocks.len() && next(&mut state).is_multiple_of(2) {
                let (block, layout, sign) = blocks.swap_remove(at);
                // SAFETY: the block has this size, and each byte has a value.
                let bytes = unsafe { slice::from_raw_parts(block, layout.size()) };
                assert!(bytes.iter().all(|byte| *byte == sign));
                // SAFETY: the block is from this limit, and nobody uses it after this.
                unsafe { limit.dealloc(block, layout) };
                continue;
            } else {
                let layout = Layout::from_size_align(size, 1 << (step % 5)).unwrap();
                // SAFETY: the size is not zero.
                let new = unsafe { limit.alloc_zeroed(layout) };
                if !new.is_null() {
                    blocks.push((new, layout, sign));
                }
                new
            };
            let is_there = !new.is_null();
            answers[usize::from(is_there)] += 1;
            if let Some(most) = most {
                assert_eq!(is_there, live + size <= most, "step {step}");
            }
            if is_there {
                let (block, layout, sign) =
                    if is_change { blocks[at] } else { *blocks.last().unwrap() };
                // SAFETY: the block has this size.
                unsafe { block.write_bytes(sign, layout.size()) };
            }
        }
        for (block, layout, _) in blocks {
            // SAFETY: the block is from this limit, and nobody uses it after this.
            unsafe { limit.dealloc(block, layout) };
        }
        answers
    }

    #[test]
    fn each_answer_is_the_one_of_an_exact_sum() {
        for seed in 1..=20 {
            let limit = Limit::new();
            assert!(limit.set(60_000));
            let [refused, given] = work(&limit, seed, Some(60_000));
            assert!(refused > 100 && given > 100, "{refused} {given}");
            assert_eq!(limit.used.load(Relaxed), 0);
        }
    }

    #[test]
    fn many_threads_never_have_more_than_the_limit() {
        let limit = &Limit::new();
        assert!(limit.set(100_000));
        thread::scope(|scope| {
            let all = (1..=4).map(|seed| scope.spawn(move || work(limit, seed, None)));
            let all = all.collect::<Vec<_>>();
            while !all.iter().all(thread::ScopedJoinHandle::is_finished) {
                assert!(limit.used.load(Relaxed) <= 100_000);
            }
        });
        assert_eq!(limit.used.load(Relaxed), 0);
    }

    #[test]
    fn a_size_that_is_too_large_changes_nothing() {
        let limit = Limit::new();
        assert!(limit.take(10) && !limit.take(usize::MAX));
        assert!(!limit.set(9) && !limit.take(1) && limit.set(10) && !limit.take(1));
        assert_eq!(limit.used.load(Relaxed), 10);
    }
}
