//! `LEONIDA_TITLE_REBAR=taken`: taken buffers of the title's write-combined
//! heap made in card memory the CPU maps, in the title's address window.
//!
//! A taken buffer (`crate::wcheap`) is the GPU's from its creation to its
//! release; the CPU writes it under a lock and never reads it. Its host copy
//! was a buffer of its own on the card, to which the whole buffer went up
//! from title memory at each write lock's close. Here its memory is a block
//! of one heap in the card's memory that the CPU maps (the steered mapping
//! of `crate::titlebar`), and its host copy is a buffer placed over the same
//! bytes: nothing goes up.
//!
//! - [`Blocks`]: the region's allocator, 64 KiB blocks (a placed buffer
//!   starts on a 64 KiB line). A freed block rests until the card is done
//!   with work recorded before the free ([`rested`]).

use std::collections::BTreeMap;

/// A block's line and size unit: a placed buffer's alignment.
pub const GRANULE: usize = 64 << 10;

/// When a block was freed: the last submission started then, and the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub started: u64,
    pub frame: u64,
}

/// Whether a block freed at `stamp` may be handed out again: every
/// submission started before the free has finished, and two frames have
/// begun since (lists recorded before the free and submitted after it).
pub fn rested(stamp: Stamp, finished: u64, frame: u64) -> bool {
    finished >= stamp.started && frame >= stamp.frame + 2
}

/// What the region holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Figures {
    pub live: usize,
    pub live_bytes: usize,
    pub asked_bytes: usize,
    pub free_bytes: usize,
    pub largest_free: usize,
    pub resting_bytes: usize,
}

struct Live {
    len: usize,
    asked: usize,
    token: u64,
}

/// The blocks of a region of `len` bytes, by offset.
pub struct Blocks {
    free: BTreeMap<usize, usize>,
    live: BTreeMap<usize, Live>,
    resting: Vec<(usize, usize, Stamp)>,
}

impl Blocks {
    pub fn new(len: usize) -> Blocks {
        let len = len / GRANULE * GRANULE;
        Blocks {
            free: if len > 0 { BTreeMap::from([(0, len)]) } else { BTreeMap::new() },
            live: BTreeMap::new(),
            resting: Vec::new(),
        }
    }

    /// `[at, at + len)` is free again, joined to the free ranges it touches.
    fn put_free(&mut self, mut at: usize, mut len: usize) {
        if let Some((&before, &before_len)) = self.free.range(..at).next_back()
            && before + before_len == at
        {
            self.free.remove(&before);
            (at, len) = (before, before_len + len);
        }
        if let Some(after_len) = self.free.remove(&(at + len)) {
            len += after_len;
        }
        self.free.insert(at, len);
    }

    /// A block for `asked` bytes carrying `token`: the lowest free range that
    /// holds its granules. Blocks that have `rested` go back to the free
    /// ranges first. `None`: no bytes asked, or no range holds it.
    pub fn alloc(&mut self, asked: usize, token: u64, rested: impl Fn(Stamp) -> bool) -> Option<usize> {
        let (back, still): (Vec<_>, Vec<_>) = std::mem::take(&mut self.resting).into_iter().partition(|r| rested(r.2));
        self.resting = still;
        for (at, len, _) in back {
            self.put_free(at, len);
        }
        if asked == 0 {
            return None;
        }
        let len = asked.checked_next_multiple_of(GRANULE)?;
        let (&at, &range) = self.free.iter().find(|&(_, &range)| range >= len)?;
        self.free.remove(&at);
        if range > len {
            self.free.insert(at + len, range - len);
        }
        self.live.insert(at, Live { len, asked, token });
        Some(at)
    }

    /// The block at `at` is freed at `stamp`: its token. `None`: no live block starts there.
    pub fn free(&mut self, at: usize, stamp: Stamp) -> Option<u64> {
        let block = self.live.remove(&at)?;
        self.resting.push((at, block.len, stamp));
        Some(block.token)
    }

    /// The live block that starts at `at`: its bytes and its token.
    pub fn block(&self, at: usize) -> Option<(usize, u64)> {
        self.live.get(&at).map(|b| (b.len, b.token))
    }

    pub fn figures(&self) -> Figures {
        Figures {
            live: self.live.len(),
            live_bytes: self.live.values().map(|b| b.len).sum(),
            asked_bytes: self.live.values().map(|b| b.asked).sum(),
            free_bytes: self.free.values().sum(),
            largest_free: self.free.values().copied().max().unwrap_or(0),
            resting_bytes: self.resting.iter().map(|r| r.1).sum(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALWAYS: fn(Stamp) -> bool = |_| true;
    const NEVER: fn(Stamp) -> bool = |_| false;
    const STAMP: Stamp = Stamp { started: 7, frame: 100 };

    #[test]
    fn blocks_are_whole_granules_lowest_first() {
        let mut b = Blocks::new(8 * GRANULE);
        assert_eq!(b.alloc(1, 11, ALWAYS), Some(0));
        assert_eq!(b.alloc(GRANULE + 1, 12, ALWAYS), Some(GRANULE));
        assert_eq!(b.alloc(GRANULE, 13, ALWAYS), Some(3 * GRANULE));
        assert_eq!(b.block(GRANULE), Some((2 * GRANULE, 12)));
        assert_eq!(b.block(GRANULE + 16), None, "only a block's first address names it");
        let f = b.figures();
        assert_eq!(
            (f.live, f.live_bytes, f.asked_bytes, f.free_bytes),
            (3, 4 * GRANULE, 2 * GRANULE + 2, 4 * GRANULE)
        );
    }

    #[test]
    fn a_full_region_refuses_and_takes_nothing() {
        let mut b = Blocks::new(2 * GRANULE);
        assert_eq!(b.alloc(2 * GRANULE, 1, ALWAYS), Some(0));
        assert_eq!(b.alloc(1, 2, ALWAYS), None);
        assert_eq!(b.alloc(0, 3, ALWAYS), None, "nothing is made for no bytes");
        assert_eq!(b.figures().live, 1);
    }

    #[test]
    fn a_freed_block_rests_then_merges_with_its_neighbours() {
        let mut b = Blocks::new(4 * GRANULE);
        let [a, c, d] = [b.alloc(GRANULE, 1, ALWAYS), b.alloc(GRANULE, 2, ALWAYS), b.alloc(2 * GRANULE, 3, ALWAYS)]
            .map(Option::unwrap);
        assert_eq!(b.free(c, STAMP), Some(2));
        assert_eq!(b.free(c, STAMP), None, "freed once");
        assert_eq!(b.free(GRANULE / 2, STAMP), None, "no block starts there");
        // Resting: not handed out again yet.
        assert_eq!(b.alloc(GRANULE, 4, NEVER), None);
        assert_eq!(b.figures().resting_bytes, GRANULE);
        // Rested: handed out again.
        assert_eq!(b.alloc(GRANULE, 4, ALWAYS), Some(c));
        // All freed and rested: the four granules are one range again.
        assert_eq!(b.free(a, STAMP), Some(1));
        assert_eq!(b.free(c, STAMP), Some(4));
        assert_eq!(b.free(d, STAMP), Some(3));
        assert_eq!(b.alloc(4 * GRANULE, 5, ALWAYS), Some(0), "all four merged");
    }

    #[test]
    fn fragments_do_not_take_a_larger_block() {
        let mut b = Blocks::new(4 * GRANULE);
        let at: Vec<usize> = (0..4).map(|i| b.alloc(GRANULE, i, ALWAYS).unwrap()).collect();
        b.free(at[0], STAMP);
        b.free(at[2], STAMP);
        assert_eq!(b.alloc(2 * GRANULE, 9, ALWAYS), None);
        assert_eq!(b.figures().largest_free, GRANULE);
        assert_eq!(b.alloc(GRANULE, 9, ALWAYS), Some(at[0]));
    }

    #[test]
    fn a_block_has_rested_when_the_card_is_done_and_two_frames_have_begun() {
        let s = Stamp { started: 7, frame: 100 };
        assert!(!rested(s, 6, 102), "a submission started before the free has not finished");
        assert!(!rested(s, 7, 101), "one frame only");
        assert!(rested(s, 7, 102));
    }
}
