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
//! - [`Region`]: the region's range, its blocks and its counts;
//!   [`Region::allocate`] routes a creation by its predicted kind,
//!   [`Region::give_back`] a release by its address. The title's allocator
//!   never sees a region address: each block carries a small allocation of
//!   the title's own (its token), which is what the title frees.
//!
//! The region's memory is written here (a block is zeroed when it is handed
//! out) and never read: a read of it crosses the bus.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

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

/// The bytes of the title's own allocation a block carries.
pub const TOKEN: u64 = 16;

/// Since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub routed: u64,
    pub routed_bytes: u64,
    pub released: u64,
    /// Creations left to the title's heap: no block fits; no token.
    pub full: u64,
    pub no_token: u64,
    /// Region addresses that reached a free with no live block there.
    pub stray: u64,
}

/// A card region: `[base, base + len)` of mapped card memory.
pub struct Region {
    base: usize,
    len: usize,
    route: crate::titlebar::Route,
    blocks: Mutex<Blocks>,
    counts: [AtomicU64; 6],
}

impl Region {
    pub fn new(base: usize, len: usize, route: crate::titlebar::Route) -> Region {
        Region { base, len, route, blocks: Mutex::new(Blocks::new(len)), counts: [const { AtomicU64::new(0) }; 6] }
    }

    fn blocks(&self) -> std::sync::MutexGuard<'_, Blocks> {
        self.blocks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `at` lies in the region.
    pub fn holds(&self, at: usize) -> bool {
        at >= self.base && at - self.base < self.len
    }

    /// A block for a creation of `kind` allocating `size` bytes, if the
    /// route takes the kind: its address, zeroed, with a token of
    /// [`TOKEN`] bytes from `title_alloc`. `None`: the title's allocator
    /// makes it (a kind not routed, no bytes, no token, or no room; the last
    /// two counted, the token given back through `title_free`).
    pub fn allocate(
        &self,
        kind: Option<crate::wcheap::Kind>,
        size: usize,
        rested: &dyn Fn(Stamp) -> bool,
        title_alloc: &dyn Fn(u64) -> u64,
        title_free: &dyn Fn(u64),
    ) -> Option<usize> {
        if size == 0 || !kind.is_some_and(|kind| self.route.routes(kind)) {
            return None;
        }
        let token = title_alloc(TOKEN);
        if token == 0 {
            self.counts[4].fetch_add(1, Relaxed);
            return None;
        }
        let block = {
            let mut blocks = self.blocks();
            blocks.alloc(size, token, rested).and_then(|at| blocks.block(at).map(|(len, _)| (at, len)))
        };
        let Some((at, len)) = block else {
            title_free(token);
            self.counts[3].fetch_add(1, Relaxed);
            return None;
        };
        // SAFETY: a block of the region's mapping, `len` bytes, no one else's
        // (handed out under the lock; rested since its last owner). Written,
        // not read.
        unsafe { std::ptr::write_bytes((self.base + at) as *mut u8, 0, len) };
        // The zeros are on the bus before the title or the card has the block.
        crate::cardwrite::fence();
        self.counts[0].fetch_add(1, Relaxed);
        self.counts[1].fetch_add(size as u64, Relaxed);
        Some(self.base + at)
    }

    /// What the title's free is handed in place of `memory`: itself if it is
    /// not the region's; the token of the live block that starts there,
    /// freed here at `stamp`; `None` for a region address with no live block
    /// (counted): never the title's to free.
    pub fn give_back(&self, memory: usize, stamp: Stamp) -> Option<u64> {
        if !self.holds(memory) {
            return Some(memory as u64);
        }
        let token = self.blocks().free(memory - self.base, stamp);
        self.counts[if token.is_some() { 2 } else { 5 }].fetch_add(1, Relaxed);
        token
    }

    /// Whether `at`, reaching the title's own free, is a region address
    /// (counted): it must not go on to the title's allocator.
    pub fn stray_free(&self, at: usize) -> bool {
        let stray = self.holds(at);
        if stray {
            self.counts[5].fetch_add(1, Relaxed);
        }
        stray
    }

    /// The live block that starts at the address `at`: its offset in the region and its bytes.
    pub fn block(&self, at: usize) -> Option<(usize, usize)> {
        let offset = at.checked_sub(self.base)?;
        self.blocks().block(offset).map(|(len, _)| (offset, len))
    }

    pub fn figures(&self) -> Figures {
        self.blocks().figures()
    }

    pub fn counts(&self) -> Counts {
        let c: [u64; 6] = std::array::from_fn(|i| self.counts[i].load(Relaxed));
        Counts { routed: c[0], routed_bytes: c[1], released: c[2], full: c[3], no_token: c[4], stray: c[5] }
    }
}

/// The region's figures in one line.
pub fn figures_line(len: usize, f: Figures, c: Counts) -> String {
    let mib = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    format!(
        "title rebar region of {} MiB: {} buffers in {:.2} MiB of blocks ({:.2} MiB asked), {:.2} MiB free (largest \
         {:.2} MiB), {:.2} MiB resting; since the start {} routed ({:.2} MiB), {} released; left to the title's heap: {} \
         region full, {} no token; {} region addresses that reached a free with no live block (expected 0)",
        len >> 20,
        f.live,
        mib(f.live_bytes),
        mib(f.asked_bytes),
        mib(f.free_bytes),
        mib(f.largest_free),
        mib(f.resting_bytes),
        c.routed,
        mib(c.routed_bytes as usize),
        c.released,
        c.full,
        c.no_token,
        c.stray,
    )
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

    use crate::titlebar::Route;
    use crate::wcheap::Kind;
    use std::cell::RefCell;

    /// A region over plain memory of ours, and the title's allocator as two lists.
    struct Fixture {
        memory: Vec<u8>,
        region: Region,
        handed: RefCell<Vec<u64>>,
        freed: RefCell<Vec<u64>>,
    }

    fn fixture(route: Route, granules: usize) -> Fixture {
        let mut memory = vec![0xAAu8; granules * GRANULE];
        let region = Region::new(memory.as_mut_ptr() as usize, memory.len(), route);
        Fixture { memory, region, handed: RefCell::default(), freed: RefCell::default() }
    }

    impl Fixture {
        fn allocate(&self, kind: Kind, size: usize) -> Option<usize> {
            let title_alloc = |bytes: u64| {
                assert_eq!(bytes, TOKEN);
                let token = 0x5000 + self.handed.borrow().len() as u64 * 16;
                self.handed.borrow_mut().push(token);
                token
            };
            self.region.allocate(Some(kind), size, &|_| true, &title_alloc, &|token| {
                self.freed.borrow_mut().push(token)
            })
        }
    }

    #[test]
    fn a_routed_creation_gets_a_zeroed_block_and_a_token() {
        let f = fixture(Route::Rings, 4);
        let fences = crate::cardwrite::FENCES.get();
        let at = f.allocate(Kind::TakenRing, 100).expect("routed");
        assert_eq!(at, f.memory.as_ptr() as usize);
        assert!(f.region.holds(at) && f.region.holds(at + GRANULE) && !f.region.holds(at + 4 * GRANULE));
        assert!(f.memory[..GRANULE].iter().all(|&b| b == 0), "the block is zeroed");
        assert_eq!(f.memory[GRANULE], 0xAA, "and nothing past it");
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1, "the zeros are on the bus before the block is handed out");
        assert_eq!(*f.handed.borrow(), vec![0x5000]);
        assert_eq!(f.region.block(at), Some((0, GRANULE)), "its offset and bytes");
        let second = f.allocate(Kind::TakenRing, GRANULE).expect("routed");
        assert_eq!(f.region.block(second), Some((GRANULE, GRANULE)));
    }

    #[test]
    fn other_kinds_and_no_bytes_go_to_the_titles_allocator_untouched() {
        let f = fixture(Route::Rings, 4);
        for kind in [Kind::Taken, Kind::Object, Kind::Mirrored, Kind::ReadbackObject, Kind::Texture, Kind::Borrowed] {
            assert_eq!(f.allocate(kind, 4096), None, "{kind:?}");
        }
        assert_eq!(f.allocate(Kind::TakenRing, 0), None);
        assert_eq!(f.region.allocate(None, 4096, &|_| true, &|_| panic!("no token asked"), &|_| panic!()), None);
        assert!(f.handed.borrow().is_empty());
        assert_eq!(f.region.counts(), Counts::default());
        assert!(f.memory.iter().all(|&b| b == 0xAA), "nothing written");
        assert!(fixture(Route::All, 4).allocate(Kind::Taken, 4096).is_some());
    }

    #[test]
    fn a_full_region_falls_back_and_gives_its_token_back() {
        let f = fixture(Route::Rings, 2);
        assert!(f.allocate(Kind::TakenRing, 2 * GRANULE).is_some());
        assert_eq!(f.allocate(Kind::TakenRing, 1), None);
        assert_eq!(*f.freed.borrow(), vec![0x5010], "the token of the block not made");
        let c = f.region.counts();
        assert_eq!((c.routed, c.routed_bytes, c.full), (1, 2 * GRANULE as u64, 1));
    }

    #[test]
    fn no_token_falls_back() {
        let f = fixture(Route::Rings, 2);
        assert_eq!(
            f.region.allocate(Some(Kind::TakenRing), 4096, &|_| true, &|_| 0, &|_| panic!("nothing to free")),
            None
        );
        assert_eq!(f.region.counts().no_token, 1);
        assert_eq!(f.region.figures().live, 0);
    }

    #[test]
    fn a_release_is_routed_by_address_and_never_reaches_the_title_as_a_region_address() {
        let f = fixture(Route::Rings, 4);
        let at = f.allocate(Kind::TakenRing, 4096).expect("routed");
        let stamp = Stamp { started: 1, frame: 1 };
        // An address outside: the title's own, handed back as it is.
        assert_eq!(f.region.give_back(0x1234_0000, stamp), Some(0x1234_0000));
        // A live block: freed here, its token for the title.
        assert_eq!(f.region.give_back(at, stamp), Some(0x5000));
        assert_eq!(f.region.block(at), None);
        // The same address again, or one inside a block: nothing for the title.
        assert_eq!(f.region.give_back(at, stamp), None);
        assert_eq!(f.region.give_back(at + 16, stamp), None);
        let c = f.region.counts();
        assert_eq!((c.released, c.stray), (1, 2));
        // The safety net at the title's own free.
        assert!(f.region.stray_free(at + GRANULE) && !f.region.stray_free(0x1234_0000));
        assert_eq!(f.region.counts().stray, 3);
    }

    #[test]
    fn figures_line_gives_the_region_and_the_fallbacks() {
        let f = fixture(Route::Rings, 4);
        f.allocate(Kind::TakenRing, 100);
        assert_eq!(
            figures_line(4 * GRANULE, f.region.figures(), f.region.counts()),
            "title rebar region of 0 MiB: 1 buffers in 0.06 MiB of blocks (0.00 MiB asked), 0.19 MiB free (largest \
             0.19 MiB), 0.00 MiB resting; since the start 1 routed (0.00 MiB), 0 released; left to the title's heap: 0 \
             region full, 0 no token; 0 region addresses that reached a free with no live block (expected 0)"
        );
    }
}
