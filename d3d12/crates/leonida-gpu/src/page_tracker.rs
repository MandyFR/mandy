//! Logic ported from shadPS4 (memory_tracker.h, region_manager.h, page_manager.cpp), Copyright
//! shadPS4 Emulator Project, GPL-2.0-or-later; the widened invalidation follows Xenia
//! (shared_memory.cc), Copyright 2020 Ben Vanik, BSD 3-Clause license.
//!
//! Which 4 KiB pages of a title buffer were touched by the CPU, and which by the card, so only
//! those are watched and copied. Nothing is tracked up front: a region is a 16 MiB span that holds
//! two bitsets (CPU-written, card-written), a summary bit per 64-bit word to skip empty words, and
//! a `u8` watcher count per page (reads and writes) that saturates. A debug build asserts instead
//! of losing a count on overflow or underflow, because a lost count could unprotect a page while a
//! watcher still needs it. A page is protected only while a watcher counts it, and the protection
//! changes a single operation makes are coalesced into contiguous runs, one [`Protector::protect`]
//! call per run.
//!
//! The widened invalidation follows Xenia: a CPU write also marks the neighbouring pages of its
//! 64-page block as CPU-written, except the pages the card wrote (their data is not in sync with
//! the CPU and cannot be re-uploaded), so an upload catches stale neighbours before they fault.
//!
//! The port keeps shadPS4's 16 MiB region (`HIGHER_PAGE_BITS`) and 64 pages per word, and replaces
//! its flat top tier with a two-level table allocated as regions appear.
//!
//! Xenia's BSD 3-Clause notice, kept for the widened invalidation:
//!
//! ```text
//! Copyright 2020 Ben Vanik. All rights reserved.
//!
//! Redistribution and use in source and binary forms, with or without modification, are permitted
//! provided that the following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this list of
//!    conditions and the following disclaimer.
//! 2. Redistributions in binary form must reproduce the above copyright notice, this list of
//!    conditions and the following disclaimer in the documentation and/or other materials provided
//!    with the distribution.
//! 3. Neither the name of the copyright holder nor the names of its contributors may be used to
//!    endorse or promote products derived from this software without specific prior written
//!    permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
//! IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY
//! AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
//! CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
//! CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
//! THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR
//! OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
//! POSSIBILITY OF SUCH DAMAGE.
//! ```

/// The watched unit, the console's page and the kernel's.
pub const PAGE_SIZE: usize = 4096;
/// Pages in a 64-bit word of a bitset.
pub const PAGES_PER_WORD: usize = 64;
/// Pages per widened-invalidation block.
pub const PAGES_PER_BLOCK: usize = 64;
/// Pages in a region, shadPS4's `HIGHER_PAGE_BITS`.
pub const REGION_PAGES: usize = 4096;
/// A region's span in bytes: 16 MiB.
pub const REGION_SIZE: usize = REGION_PAGES * PAGE_SIZE;

/// Views shadPS4's 40-bit CPU address space.
const MAX_ADDRESS: usize = 1 << 40;

/// Bitset words per region.
const REGION_WORDS: usize = REGION_PAGES / PAGES_PER_WORD;

/// Top-tier entries: each points at a 256-region table allocated on demand.
const LEVEL_ONE: usize = 1 << 8;
/// Regions per top-tier entry.
const LEVEL_TWO: usize = 1 << 8;

/// The access the card and the CPU may have to a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    ReadOnly,
    NoAccess,
}

/// Applies a protection change to the title's memory. One call per contiguous run.
pub trait Protector {
    fn protect(&mut self, base: usize, len: usize, access: Access);
}

/// Protects pages with `VirtualProtect`. On a host that has no such call it does nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsProtector;

impl Protector for WindowsProtector {
    fn protect(&mut self, base: usize, len: usize, access: Access) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Memory::{
                PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, VirtualProtect,
            };
            let prot = match access {
                Access::ReadWrite => PAGE_READWRITE,
                Access::ReadOnly => PAGE_READONLY,
                Access::NoAccess => PAGE_NOACCESS,
            };
            let mut old = 0;
            // SAFETY: the caller hands page-aligned `base` and a whole number of pages in `len`,
            // naming memory the title owns.
            let ok =
                unsafe { VirtualProtect(base as *const core::ffi::c_void, len, prot, &mut old) };
            if ok == 0 {
                // A failed protection call leaves pages in the wrong state; surface it in a debug
                // build but never panic in release, where the whole call is compiled out.
                debug_assert!(false, "VirtualProtect failed for {len} bytes at {base:#x}");
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (base, len, access);
        }
    }
}

/// Which modification bitset an operation names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    Cpu,
    Gpu,
}

/// Which watcher count an observer changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watcher {
    Read,
    Write,
}

/// A region's set bits, with one summary bit per word so empty words are skipped.
#[derive(Clone)]
struct Bits {
    words: [u64; REGION_WORDS],
    summary: u64,
}

impl Bits {
    fn new() -> Bits {
        Bits {
            words: [0; REGION_WORDS],
            summary: 0,
        }
    }

    fn get(&self, page: usize) -> bool {
        self.words[page / PAGES_PER_WORD] & (1 << (page % PAGES_PER_WORD)) != 0
    }

    fn set(&mut self, page: usize) {
        let word = page / PAGES_PER_WORD;
        self.words[word] |= 1 << (page % PAGES_PER_WORD);
        self.summary |= 1 << word;
    }

    fn clear(&mut self, page: usize) {
        let word = page / PAGES_PER_WORD;
        self.words[word] &= !(1 << (page % PAGES_PER_WORD));
        if self.words[word] == 0 {
            self.summary &= !(1 << word);
        }
    }

    /// Whether any page in the local range `first..last` is set.
    fn any_in(&self, first: usize, last: usize) -> bool {
        let last_word = last.div_ceil(PAGES_PER_WORD);
        (first / PAGES_PER_WORD..last_word).any(|word| {
            self.summary & (1 << word) != 0 && self.words[word] & word_mask(first, last, word) != 0
        })
    }
}

/// Which bits of `word` fall in the local page range `first..last`.
fn word_mask(first: usize, last: usize, word: usize) -> u64 {
    let lo = if word == first / PAGES_PER_WORD {
        first % PAGES_PER_WORD
    } else {
        0
    };
    let hi = if word + 1 == last.div_ceil(PAGES_PER_WORD) {
        (last - 1) % PAGES_PER_WORD + 1
    } else {
        PAGES_PER_WORD
    };
    let low = u64::MAX << lo;
    let high = if hi == 64 { u64::MAX } else { (1 << hi) - 1 };
    low & high
}

/// One region's state: two modification bitsets and each page's observer counts.
struct Region {
    cpu: Bits,
    gpu: Bits,
    // Per-page observers. The `u8` saturates at 255; a debug build asserts instead of losing a
    // count on overflow or underflow, since a lost count could unprotect a page too early.
    write_watchers: Box<[u8]>,
    read_watchers: Box<[u8]>,
}

impl Region {
    fn new() -> Region {
        Region {
            cpu: Bits::new(),
            gpu: Bits::new(),
            write_watchers: vec![0; REGION_PAGES].into_boxed_slice(),
            read_watchers: vec![0; REGION_PAGES].into_boxed_slice(),
        }
    }

    fn bits(&self, domain: Domain) -> &Bits {
        match domain {
            Domain::Cpu => &self.cpu,
            Domain::Gpu => &self.gpu,
        }
    }

    fn bits_mut(&mut self, domain: Domain) -> &mut Bits {
        match domain {
            Domain::Cpu => &mut self.cpu,
            Domain::Gpu => &mut self.gpu,
        }
    }
}

/// What the CPU and the card wrote, and who watches which page.
///
/// # Thread safety
///
/// Not internally synchronized: every method takes `&mut self`, so one tracker is used by one
/// thread at a time. Wrap it in a [`std::sync::Mutex`] to share it. It is [`Send`] whenever the
/// [`Protector`] is; the Windows protector keeps no state and is both `Send` and `Sync`.
pub struct PageTracker<P: Protector = WindowsProtector> {
    levels: [Option<Box<[Option<Box<Region>>; LEVEL_TWO]>>; LEVEL_ONE],
    protector: P,
}

impl<P: Protector> PageTracker<P> {
    pub fn new(protector: P) -> PageTracker<P> {
        PageTracker {
            levels: std::array::from_fn(|_| None),
            protector,
        }
    }

    /// The CPU wrote `addr..addr + len`; those pages must be uploaded before the card reads them.
    pub fn mark_cpu_modified(&mut self, addr: usize, len: usize) {
        self.mark(addr, len, Domain::Cpu);
    }

    /// The card wrote `addr..addr + len`; those pages hold data the CPU has not seen yet.
    pub fn mark_gpu_modified(&mut self, addr: usize, len: usize) {
        self.mark(addr, len, Domain::Gpu);
    }

    fn mark(&mut self, addr: usize, len: usize, domain: Domain) {
        let (first, last) = pages(addr, len);
        let runs = self.apply_pages(first, last, true, |region, page, _| {
            region.bits_mut(domain).set(page);
        });
        self.apply_protection(&runs);
    }

    /// As [`Self::mark_cpu_modified`], also marking the rest of each 64-page block the CPU did not
    /// write, except the pages the card wrote.
    pub fn mark_cpu_modified_widened(&mut self, addr: usize, len: usize) {
        let (first, last) = pages(addr, len);
        if first == last {
            return;
        }
        let block_first = first / PAGES_PER_BLOCK * PAGES_PER_BLOCK;
        let block_last = last
            .div_ceil(PAGES_PER_BLOCK)
            .saturating_mul(PAGES_PER_BLOCK)
            .min(MAX_ADDRESS / PAGE_SIZE);
        let runs = self.apply_pages(block_first, block_last, true, |region, page, global| {
            if (first..last).contains(&global) || !region.gpu.get(page) {
                region.cpu.set(page);
            }
        });
        self.apply_protection(&runs);
    }

    /// Whether any page the request covers is marked modified in `domain`.
    pub fn is_modified(&self, addr: usize, len: usize, domain: Domain) -> bool {
        let (first, last) = pages(addr, len);
        let mut page = first;
        while page < last {
            let region = page / REGION_PAGES;
            let base = region * REGION_PAGES;
            let end = last.min(base + REGION_PAGES);
            if let Some(state) = self.region(region)
                && state.bits(domain).any_in(page - base, end - base)
            {
                return true;
            }
            page = end;
        }
        false
    }

    /// Calls `f` once per run of contiguous modified pages the request covers, and clears those
    /// pages when `drain` is set (as an upload or a readback does).
    pub fn for_each_modified_range(
        &mut self,
        addr: usize,
        len: usize,
        domain: Domain,
        drain: bool,
        mut f: impl FnMut(usize, usize),
    ) {
        let (first, last) = pages(addr, len);
        let runs = self.modified_runs(first, last, domain);
        if drain {
            for &(start, end) in &runs {
                let protection = self.apply_pages(start, end, false, |region, page, _| {
                    region.bits_mut(domain).clear(page);
                });
                self.apply_protection(&protection);
            }
        }
        for (start, end) in runs {
            f(start * PAGE_SIZE, (end - start) * PAGE_SIZE);
        }
    }

    /// The runs of contiguous modified pages in `first..last`, word by word, skipping empty words.
    fn modified_runs(&self, first: usize, last: usize, domain: Domain) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut page = first;
        while page < last {
            let region = page / REGION_PAGES;
            let base = region * REGION_PAGES;
            let end = last.min(base + REGION_PAGES);
            if let Some(state) = self.region(region) {
                let bits = state.bits(domain);
                let first_local = page - base;
                let last_local = end - base;
                for word in first_local / PAGES_PER_WORD..last_local.div_ceil(PAGES_PER_WORD) {
                    if bits.summary & (1 << word) == 0 {
                        continue;
                    }
                    let mut set = bits.words[word] & word_mask(first_local, last_local, word);
                    while set != 0 {
                        let global = base + word * PAGES_PER_WORD + set.trailing_zeros() as usize;
                        match runs.last_mut() {
                            Some((_, run_end)) if *run_end == global => *run_end = global + 1,
                            _ => runs.push((global, global + 1)),
                        }
                        set &= set - 1;
                    }
                }
            }
            page = end;
        }
        runs
    }

    /// Adds one observer that needs the pages watched.
    pub fn add_watcher(&mut self, addr: usize, len: usize, watcher: Watcher) {
        self.change_watchers(addr, len, watcher, true);
    }

    /// Removes one observer; the pages are unprotected once the last one goes.
    pub fn remove_watcher(&mut self, addr: usize, len: usize, watcher: Watcher) {
        self.change_watchers(addr, len, watcher, false);
    }

    fn change_watchers(&mut self, addr: usize, len: usize, watcher: Watcher, add: bool) {
        let (first, last) = pages(addr, len);
        // Adding an observer tracks the pages; removing one never creates a region of its own.
        let runs = self.apply_pages(first, last, add, |region, page, _| {
            let counter = match watcher {
                Watcher::Read => &mut region.read_watchers[page],
                Watcher::Write => &mut region.write_watchers[page],
            };
            *counter = if add {
                debug_assert!(
                    *counter < u8::MAX,
                    "watcher count saturates at 255; a later removal could unprotect early"
                );
                counter.saturating_add(1)
            } else {
                debug_assert!(
                    *counter > 0,
                    "removing a watcher that was never added would unprotect early"
                );
                counter.saturating_sub(1)
            };
        });
        self.apply_protection(&runs);
    }

    /// Applies `change` to every page in `first..last`, creating regions when `create` is set, and
    /// returns the contiguous runs whose protection changed.
    fn apply_pages(
        &mut self,
        first: usize,
        last: usize,
        create: bool,
        mut change: impl FnMut(&mut Region, usize, usize),
    ) -> Vec<(usize, usize, Access)> {
        let mut runs: Vec<(usize, usize, Access)> = Vec::new();
        let mut page = first;
        while page < last {
            let region = page / REGION_PAGES;
            let base = region * REGION_PAGES;
            let end = last.min(base + REGION_PAGES);
            let state = if create {
                self.region_mut_or_insert(region)
            } else {
                match self.region_mut(region) {
                    Some(state) => state,
                    None => {
                        page = end;
                        continue;
                    }
                }
            };
            for global in page..end {
                let local = global - base;
                let before = access(state, local);
                change(state, local, global);
                let after = access(state, local);
                if after != before {
                    match runs.last_mut() {
                        Some((_, run_end, run_access))
                            if *run_end == global && *run_access == after =>
                        {
                            *run_end = global + 1;
                        }
                        _ => runs.push((global, global + 1, after)),
                    }
                }
            }
            page = end;
        }
        runs
    }

    fn apply_protection(&mut self, runs: &[(usize, usize, Access)]) {
        for &(start, end, access) in runs {
            self.protector
                .protect(start * PAGE_SIZE, (end - start) * PAGE_SIZE, access);
        }
    }

    fn region(&self, region: usize) -> Option<&Region> {
        let level = self.levels[region / LEVEL_TWO].as_deref()?;
        level[region % LEVEL_TWO].as_deref()
    }

    fn region_mut(&mut self, region: usize) -> Option<&mut Region> {
        let level = self.levels[region / LEVEL_TWO].as_deref_mut()?;
        level[region % LEVEL_TWO].as_deref_mut()
    }

    fn region_mut_or_insert(&mut self, region: usize) -> &mut Region {
        let level = self.levels[region / LEVEL_TWO]
            .get_or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
        level[region % LEVEL_TWO].get_or_insert_with(|| Box::new(Region::new()))
    }

    /// How many regions exist. Nothing is tracked before the first write, observer or query that
    /// needs them.
    #[cfg(test)]
    fn region_count(&self) -> usize {
        self.levels
            .iter()
            .flatten()
            .map(|level| level.iter().filter(|region| region.is_some()).count())
            .sum()
    }
}

/// The access a page gets from its observer counts, unless the CPU wrote it and must see it first.
fn access(region: &Region, page: usize) -> Access {
    if region.cpu.get(page) {
        Access::ReadWrite
    } else if region.read_watchers[page] != 0 {
        Access::NoAccess
    } else if region.write_watchers[page] != 0 {
        Access::ReadOnly
    } else {
        Access::ReadWrite
    }
}

/// The pages a byte request covers, `first..last`.
fn pages(addr: usize, len: usize) -> (usize, usize) {
    if len == 0 {
        let page = addr / PAGE_SIZE;
        return (page, page);
    }
    assert!(addr < MAX_ADDRESS, "page tracker address out of range");
    let last_byte = addr
        .checked_add(len - 1)
        .expect("page tracker range overflows");
    assert!(last_byte < MAX_ADDRESS, "page tracker range out of range");
    (addr / PAGE_SIZE, last_byte / PAGE_SIZE + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recording {
        calls: Vec<(usize, usize, Access)>,
    }

    impl Protector for Recording {
        fn protect(&mut self, base: usize, len: usize, access: Access) {
            self.calls.push((base, len, access));
        }
    }

    fn tracker() -> PageTracker<Recording> {
        PageTracker::new(Recording::default())
    }

    fn addr(page: usize) -> usize {
        page * PAGE_SIZE
    }

    #[test]
    fn merged_ranges_on_word_and_region_boundaries() {
        let mut t = tracker();
        t.mark_cpu_modified(addr(60), 6 * PAGE_SIZE);
        t.mark_cpu_modified(addr(100), 5 * PAGE_SIZE);
        t.mark_cpu_modified(addr(105), 5 * PAGE_SIZE);
        t.mark_cpu_modified(addr(4094), 4 * PAGE_SIZE);

        let mut got = Vec::new();
        t.for_each_modified_range(0, 8192 * PAGE_SIZE, Domain::Cpu, false, |base, len| {
            got.push((base, len));
        });

        assert_eq!(
            got,
            vec![
                (addr(60), 6 * PAGE_SIZE),
                (addr(100), 10 * PAGE_SIZE),
                (addr(4094), 4 * PAGE_SIZE),
            ]
        );
    }

    #[test]
    fn watchers_protect_until_last_removed_in_one_range() {
        let mut t = tracker();
        let base = addr(200);
        let len = 3 * PAGE_SIZE;

        t.add_watcher(base, len, Watcher::Write);
        assert_eq!(t.protector.calls.len(), 1);
        assert_eq!(t.protector.calls[0], (base, len, Access::ReadOnly));

        t.add_watcher(base, len, Watcher::Write);
        assert_eq!(t.protector.calls.len(), 1, "same access makes no new call");

        t.remove_watcher(base, len, Watcher::Write);
        assert_eq!(t.protector.calls.len(), 1, "one watcher per page is left");

        t.remove_watcher(base, len, Watcher::Write);
        assert_eq!(t.protector.calls.len(), 2);
        assert_eq!(t.protector.calls[1], (base, len, Access::ReadWrite));
    }

    #[test]
    fn drained_cpu_pages_are_protected_again_and_untouched_regions_stay_absent() {
        let mut t = tracker();
        let page = 300;
        t.add_watcher(addr(page), PAGE_SIZE, Watcher::Write);
        assert_eq!(
            t.protector.calls.last(),
            Some(&(addr(page), PAGE_SIZE, Access::ReadOnly))
        );

        t.mark_cpu_modified(addr(page), PAGE_SIZE);
        assert_eq!(
            t.protector.calls.last(),
            Some(&(addr(page), PAGE_SIZE, Access::ReadWrite))
        );

        let mut drained = Vec::new();
        t.for_each_modified_range(addr(page), PAGE_SIZE, Domain::Cpu, true, |base, len| {
            drained.push((base, len));
        });
        assert_eq!(drained, vec![(addr(page), PAGE_SIZE)]);
        assert!(!t.is_modified(addr(page), PAGE_SIZE, Domain::Cpu));
        assert_eq!(
            t.protector.calls.last(),
            Some(&(addr(page), PAGE_SIZE, Access::ReadOnly))
        );

        let mut fresh = tracker();
        let mut touched = false;
        fresh.for_each_modified_range(10 * REGION_SIZE, PAGE_SIZE, Domain::Cpu, false, |_, _| {
            touched = true
        });
        assert!(!touched);
        assert_eq!(fresh.region_count(), 0);
        assert!(fresh.protector.calls.is_empty());
    }

    #[test]
    fn widened_cpu_invalidation_spares_pages_the_card_wrote() {
        let mut t = tracker();
        t.mark_gpu_modified(addr(70), PAGE_SIZE);
        t.mark_cpu_modified_widened(addr(100), PAGE_SIZE);

        assert!(t.is_modified(addr(70), PAGE_SIZE, Domain::Gpu));
        assert!(
            !t.is_modified(addr(70), PAGE_SIZE, Domain::Cpu),
            "a page the card wrote is not invalidated"
        );
        assert!(
            t.is_modified(addr(64), PAGE_SIZE, Domain::Cpu),
            "block start"
        );
        assert!(
            t.is_modified(addr(127), PAGE_SIZE, Domain::Cpu),
            "block end"
        );
        assert!(
            !t.is_modified(addr(63), PAGE_SIZE, Domain::Cpu),
            "the previous block is left alone"
        );
        assert!(
            !t.is_modified(addr(128), PAGE_SIZE, Domain::Cpu),
            "the next block is left alone"
        );

        let mut runs = Vec::new();
        t.for_each_modified_range(addr(64), 64 * PAGE_SIZE, Domain::Cpu, true, |base, len| {
            runs.push((base, len));
        });
        assert_eq!(
            runs,
            vec![(addr(64), 6 * PAGE_SIZE), (addr(71), 57 * PAGE_SIZE)]
        );
        assert!(t.is_modified(addr(70), PAGE_SIZE, Domain::Gpu));
    }

    #[test]
    fn summary_bit_clears_only_after_the_last_page_of_its_word() {
        let mut bits = Bits::new();
        bits.set(0);
        bits.set(1);
        assert_eq!(bits.summary, 1, "two pages of word 0 set its summary bit");

        bits.clear(0);
        assert_eq!(bits.summary, 1, "page 1 is still set in the same word");
        assert_ne!(bits.words[0], 0);

        bits.clear(1);
        assert_eq!(bits.summary, 0, "the word is empty again");
        assert_eq!(bits.words[0], 0);
    }

    #[test]
    fn saturating_watcher_count_keeps_the_page_protected() {
        let mut t = tracker();
        let base = addr(400);
        for _ in 0..u8::MAX {
            t.add_watcher(base, PAGE_SIZE, Watcher::Write);
        }
        assert_eq!(t.protector.calls.len(), 1);
        assert_eq!(t.protector.calls[0], (base, PAGE_SIZE, Access::ReadOnly));

        // The count saturated at 255, so one removal drops it to 254 and must not deprotect.
        t.remove_watcher(base, PAGE_SIZE, Watcher::Write);
        assert_eq!(t.protector.calls.len(), 1, "a watcher is still counting");
    }

    /// A removal with no watcher left must trip the counter's `debug_assert`.
    /// That assert is compiled out under `--release`, so keep this test to debug
    /// builds: it expects the removed assert to panic.
    #[cfg(debug_assertions)]
    #[test]
    fn removing_a_watcher_at_zero_debug_asserts_without_a_protection_call() {
        let mut t = tracker();
        let base = addr(410);
        t.add_watcher(base, PAGE_SIZE, Watcher::Write);
        t.remove_watcher(base, PAGE_SIZE, Watcher::Write);
        let calls = t.protector.calls.len();

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            t.remove_watcher(base, PAGE_SIZE, Watcher::Write);
        }));
        assert!(
            result.is_err(),
            "a removal with no watcher must debug_assert"
        );
        assert_eq!(
            t.protector.calls.len(),
            calls,
            "no spurious protection call"
        );
    }

    #[test]
    fn range_across_the_top_level_table_boundary() {
        // Regions 0..255 live in `levels[0]`; region 256 starts `levels[1]`.
        let first_page = 256 * REGION_PAGES - 1;
        let mut t = tracker();
        t.mark_cpu_modified(addr(first_page), 3 * PAGE_SIZE);

        let mut got = Vec::new();
        t.for_each_modified_range(
            addr(first_page),
            3 * PAGE_SIZE,
            Domain::Cpu,
            false,
            |base, len| got.push((base, len)),
        );
        assert_eq!(got, vec![(addr(first_page), 3 * PAGE_SIZE)]);
        assert!(t.is_modified(addr(first_page), PAGE_SIZE, Domain::Cpu));
        assert!(t.is_modified(addr(256 * REGION_PAGES), PAGE_SIZE, Domain::Cpu));
    }

    #[test]
    fn read_and_write_watchers_make_no_access_until_both_are_removed() {
        let mut t = tracker();
        let base = addr(600);

        t.add_watcher(base, PAGE_SIZE, Watcher::Read);
        assert_eq!(
            t.protector.calls.last(),
            Some(&(base, PAGE_SIZE, Access::NoAccess)),
            "a read watcher forces NoAccess"
        );

        t.add_watcher(base, PAGE_SIZE, Watcher::Write);
        assert_eq!(
            t.protector.calls.len(),
            1,
            "NoAccess already covers the write watcher"
        );

        t.remove_watcher(base, PAGE_SIZE, Watcher::Read);
        assert_eq!(
            t.protector.calls.last(),
            Some(&(base, PAGE_SIZE, Access::ReadOnly)),
            "only the write watcher is left"
        );

        t.remove_watcher(base, PAGE_SIZE, Watcher::Write);
        assert_eq!(
            t.protector.calls.last(),
            Some(&(base, PAGE_SIZE, Access::ReadWrite))
        );
    }

    #[test]
    fn widened_invalidation_of_the_last_block_stays_in_its_region() {
        let mut t = tracker();
        let last = REGION_PAGES - 1;
        t.mark_cpu_modified_widened(addr(last), PAGE_SIZE);

        assert!(
            t.is_modified(addr(REGION_PAGES - 64), PAGE_SIZE, Domain::Cpu),
            "the block starts 64 pages before the last one"
        );
        assert!(t.is_modified(addr(last), PAGE_SIZE, Domain::Cpu));
        assert!(
            !t.is_modified(addr(REGION_PAGES), PAGE_SIZE, Domain::Cpu),
            "the next region's first page is untouched"
        );
        assert!(
            !t.is_modified(addr(REGION_PAGES - 65), PAGE_SIZE, Domain::Cpu),
            "the previous block is untouched"
        );
    }

    #[test]
    fn widened_invalidation_of_zero_bytes_touches_nothing() {
        let mut t = tracker();
        t.mark_cpu_modified_widened(addr(100), 0);
        assert_eq!(t.region_count(), 0);
        assert!(t.protector.calls.is_empty());
    }

    #[test]
    #[should_panic(expected = "out of range")]
    fn addresses_beyond_the_console_space_are_rejected() {
        let mut t = tracker();
        t.mark_cpu_modified(1 << 40, PAGE_SIZE);
    }

    #[test]
    fn tracker_is_send_when_the_protector_is() {
        fn assert_send<T: Send>() {}
        assert_send::<PageTracker<Recording>>();
    }
}
