//! First-fit free-list suballocator for [`MeshPool`](super::MeshPool)'s vertex
//! and index pools.

use core::ops::Range;

use super::MeshPoolError;

/// A first-fit free-list suballocator over `0..capacity` **elements**.
///
/// Elements rather than bytes: the vertex pool counts vertices and the index
/// pool counts indices, so both hand back a number a draw call takes directly.
/// One type used twice rather than two nearly-identical ones, because the two
/// pools would always need the same fix.
///
/// The invariant every method preserves: `free` is sorted by `start`, holds no
/// empty block, and holds no two blocks that touch. Coalescing on [`FreeList::free`]
/// is what maintains the last of those, and it is what makes an alloc/free/alloc
/// cycle reuse the space instead of shredding it.
#[derive(Clone, Debug)]
pub(super) struct FreeList {
    capacity: u32,
    free: Vec<Range<u32>>,
}

impl FreeList {
    /// A pool with everything free.
    pub(super) fn new(capacity: u32) -> Self {
        let mut free = Vec::new();
        // One block covering everything — and *no* block at all when there is
        // nothing to cover, because "sorted, non-empty, non-touching" is the
        // invariant every other method relies on.
        if capacity > 0 {
            free.push(0..capacity);
        }
        Self { capacity, free }
    }

    /// Takes `len` elements from the first block that can hold them, returning
    /// where they start.
    ///
    /// `None` when no *single* block is large enough, whatever the total —
    /// which is the [module docs](super)' fragmentation case, not an oversight.
    /// A zero-length request is `None` too: it has no address to hand back.
    pub(super) fn alloc(&mut self, len: u32) -> Option<u32> {
        if len == 0 {
            return None;
        }
        let index = self
            .free
            .iter()
            .position(|block| block.end - block.start >= len)?;
        let start = self.free[index].start;
        self.free[index].start += len;
        if self.free[index].is_empty() {
            self.free.remove(index);
        }
        Some(start)
    }

    /// Gives `start..start + len` back, merging it with either neighbour it
    /// touches.
    pub(super) fn free(&mut self, start: u32, len: u32) {
        if len == 0 {
            return;
        }
        let mut block = start..start + len;
        let at = self.free.partition_point(|other| other.start < start);
        debug_assert!(
            at == 0 || self.free[at - 1].end <= block.start,
            "freeing {block:?} overlaps the free block before it"
        );
        debug_assert!(
            self.free.get(at).is_none_or(|next| block.end <= next.start),
            "freeing {block:?} overlaps the free block after it"
        );
        // Absorb the following block first, so the merge into the preceding one
        // below carries it too and three neighbours collapse into one.
        if self
            .free
            .get(at)
            .is_some_and(|next| next.start == block.end)
        {
            block.end = self.free.remove(at).end;
        }
        if at > 0 && self.free[at - 1].end == block.start {
            self.free[at - 1].end = block.end;
        } else {
            self.free.insert(at, block);
        }
    }

    /// Elements free across every block.
    pub(super) fn total_free(&self) -> u32 {
        self.free.iter().map(|block| block.end - block.start).sum()
    }

    /// The largest single run, which is what an allocation can actually get.
    pub(super) fn largest_free(&self) -> u32 {
        self.free
            .iter()
            .map(|block| block.end - block.start)
            .max()
            .unwrap_or(0)
    }

    /// The error for a request this list could not satisfy, with both numbers
    /// that distinguish fragmentation from a full pool.
    pub(super) fn exhausted(&self, pool: &'static str, requested: u32) -> MeshPoolError {
        MeshPoolError::PoolExhausted {
            pool,
            requested,
            largest_free: self.largest_free(),
            total_free: self.total_free(),
            capacity: self.capacity,
        }
    }
}
