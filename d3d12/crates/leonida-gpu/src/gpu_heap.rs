//! The title's GPU heap, left unwatched (`LEONIDA_GPU_HEAP_UNWATCHED=1`, off by default; read here, and A/B-able in
//! one run with `LEONIDA_AB=<s>,LEONIDA_GPU_HEAP_UNWATCHED`).
//!
//! The title reserves one large range of GPU read-write, CPU write-combined memory whose pages it maps itself
//! (`XMemMapPhysicalPages` and the GPU's page mappings); `xmem`'s census of protections reports it (protection 0x2404,
//! kind 0x42000, flags 0x23; 1,726 MB, once in the run measured, after start-up: it is known whenever it comes). The
//! title asks for MEM_RESERVE with the 64 KiB page bits, which `xmem` makes a placeholder (kind 0x42000) with no write
//! watch: what shows there are views of sections, which the kernel cannot watch. A refresh of a host copy there goes
//! to the guards (`crate::watch`): they make its mapped blocks read-only, so that a write of the title's faults once,
//! and look again at the holes, where nothing is mapped.
//!
//! The model (gamingwithhomie/larp 56e8ad0, `crates/larp-gpu/src/regions.rs`, `POOL`; GPL-3.0-or-later) knows the
//! same reservation, by the title's flags and protection and the kind the title asks for (0x2040_2000), as the
//! title's alias pool, where render targets and pass-long buffers share physical pages; it finds no write or read of
//! the CPU's to its bytes in the title's code, and gives its host copies to the card alone, never refreshed. Taken
//! from it here: how the reservation is known, and that the CPU leaves it alone; the copies stay as they are.
//!
//! Measured here (RTX 3090, beta, one run with a probe of the heap through 480 s of play): the reservation came once,
//! after start-up, and no other reservation of the title's had its flags and protection. The probe read the heap at
//! its own addresses, sampling about every page once, and could read none of them (not committed, no access or a
//! guard page: it cannot tell which), so it compared no bytes. A write of the title's CPU through those addresses
//! would have faulted then; one through another view of the same pages is not ruled out. After loading, neither a
//! mapping nor a write of ours was told there. How much of the guards' work lies in the heap was not measured.
//!
//! With the switch on, a refresh of a range that lies wholly in the heap asks nothing: `crate::watch::writes` answers
//! from the write journal alone, and the submissions' askings of the kernel leave out what meets the heap. The guards
//! leave its blocks alone, so a write of the title's CPU there is not seen (none was, above), nor one of the title's
//! through another view of the same pages. Two things still guard blocks of the heap, as before: a range that
//! crosses its edge goes to the guards whole, and a block outside it that the guards take has the heap's views of the
//! same pages made read-only with it (`crate::watch`'s view guard, on by default). Both see more there, not less.
//!
//! The safety net: what the runtime writes or maps there itself is noted written in the journal, and the copies take
//! those pages again. File and DirectStorage reads and our title copies are noted once their bytes are in, pages
//! mapped once they are mapped. Our other writes into title memory (what the card wrote put back, readback landings,
//! textures copied back, values a list writes when it has run) are noted when they are told (`writing`) and again
//! once their bytes are in (`crate::heapfeed::layer_wrote`, the layer's one point after each of them): a copy
//! refreshed in between read the older bytes, and takes the page again. What we write at one view is noted at the
//! heap's other views of the same memory too, wherever it was written (with the view guard, as the guards opened
//! every view of a block written). Not covered, beside the title's own writes: pages the alias pool's fault handler
//! commits (`leonida_hle`'s `xmem_alias`, off by default), which tell nothing, and holes filled with nobody telling
//! (none in the probe run).
//!
//! Off, nothing changes: the reservation is kept (one store), and nothing else reads it.

use std::sync::atomic::{AtomicU64, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed};

/// The heap's block: the watch's unit (`crate::watch::PAGE`).
const BLOCK: usize = 64 << 10;

/// How `xmem` reserves the GPU heap: the kind the host is asked for (a placeholder, `MEM_RESERVE` with
/// `MEM_RESERVE_PLACEHOLDER`, and no write watch), and the title's XMem flags and own protection (GPU read-write, CPU
/// write-combined). No other of the title's 23 calls of `XMemVirtualAlloc` passes these flags and protection (the
/// model's reading, above: the write-combined heap is 0x283 and 0x2404, the 32-bit heap's write-combined parts 0x27).
const GPU_HEAP: (u32, u64, u32) = (0x4_2000, 0x23, 0x2404);

/// Whether these arguments of `XMemVirtualAlloc`, as `xmem` passes them, are the GPU heap's ([`GPU_HEAP`]).
pub(crate) fn is_gpu_heap(kind: u32, flags: u64, protect: u32) -> bool {
    (kind, flags, protect) == GPU_HEAP
}

/// The kept reservation as whole blocks: its first block in the high 32 bits, how many in the low ones (0: none).
/// One word, so a reader never sees the start of one reservation with the end of another.
static KEPT: AtomicU64 = AtomicU64::new(0);

/// In any build, since the last [`line`]: looks at the heap the write journal answered alone (`crate::watch`'s
/// `writes` and `nothing_new`, so that one refresh may be two), their KiB, and the 64 KiB pages our own writes and
/// mappings noted written there.
pub(crate) static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// [`COUNTS`]: a look at `kib` KiB of the heap that the journal answered alone.
pub(crate) fn looked(kib: u64) {
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(kib, Relaxed);
}

/// [`COUNTS`]: `pages` 64 KiB pages of the heap noted written by our own writes and mappings.
pub(crate) fn noted(pages: u64) {
    COUNTS[2].fetch_add(pages, Relaxed);
}

/// How often [`line`] is written, in milliseconds.
const LINE_EVERY_MS: u64 = 20_000;

/// With the frame meter's lines (`crate::host`), in any build: every [`LINE_EVERY_MS`] while the switch is set, what it
/// did since the last line ([`COUNTS`]), so that a run with it is told from one without by its numbers. Nothing while
/// it is not set.
pub(crate) fn line() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let Some(how) = set_by() else {
        return;
    };
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + LINE_EVERY_MS || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let [looks, kib, noted] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    let heap = kept().map_or_else(|| "none kept yet, or given back".to_owned(), |(start, end)| format!("{} MB kept", (end - start) >> 20));
    tracing::info!(
        "the title's GPU heap left unwatched ({how}; {heap}), over the last {} s: {looks} looks the write journal answered \
         alone, over {} MB; {noted} pages of 64 KiB noted written by our own writes and mappings",
        (now - last) / 1000,
        kib >> 10,
    );
}

/// `[at, at + size)` as [`KEPT`] holds it: its whole blocks (0 if none, or too far up to say).
fn pack(at: usize, size: usize) -> u64 {
    let first = at.div_ceil(BLOCK);
    let last = at.saturating_add(size) / BLOCK;
    match (u32::try_from(first), u32::try_from(last.saturating_sub(first))) {
        (Ok(first), Ok(blocks)) if blocks != 0 => u64::from(first) << 32 | u64::from(blocks),
        _ => 0,
    }
}

/// `[start, end)` of the kept reservation's whole blocks, if one is kept.
fn kept() -> Option<(usize, usize)> {
    unpack(KEPT.load(Acquire))
}

/// `[start, end)` of the blocks [`KEPT`] holds as `k`, if any.
fn unpack(k: u64) -> Option<(usize, usize)> {
    (k != 0).then(|| {
        let first = (k >> 32) as usize * BLOCK;
        (first, first + (k as u32) as usize * BLOCK)
    })
}

/// `LEONIDA_GPU_HEAP_UNWATCHED=1` (read once), or its turn in `LEONIDA_AB`.
pub(crate) fn switch_on() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("LEONIDA_GPU_HEAP_UNWATCHED") {
        return on;
    }
    #[cfg(test)]
    if UNWATCHED_IN_TEST.get() {
        return true;
    }
    env_on()
}

/// `LEONIDA_GPU_HEAP_UNWATCHED=1`, read once.
fn env_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_GPU_HEAP_UNWATCHED").is_ok_and(|v| v.trim() == "1"))
}

/// Whether a heap is kept and the switch is on now: what we write may be in it, here or through another view.
pub(crate) fn unwatched_now() -> bool {
    KEPT.load(Acquire) != 0 && switch_on()
}

/// How the switch is set for this run, for the lines that say what is done with the heap: `None` if it is not.
fn set_by() -> Option<&'static str> {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("LEONIDA_GPU_HEAP_UNWATCHED").is_some() {
        return Some("LEONIDA_GPU_HEAP_UNWATCHED in LEONIDA_AB: in the phases that turn it on");
    }
    env_on().then_some("LEONIDA_GPU_HEAP_UNWATCHED=1")
}

/// The kept heap, `k` as [`KEPT`] held it when the caller looked, is given back (`why`): watched as any memory from
/// now on. A heap kept since then is not the one the caller found freed or reserved over, and stays kept.
fn give_back(k: u64, why: &str) {
    let Some((start, end)) = unpack(k) else {
        return;
    };
    if KEPT.compare_exchange(k, 0, AcqRel, Acquire).is_err() {
        return;
    }
    let mb = (end - start) >> 20;
    match set_by() {
        Some(how) => tracing::info!("the title's GPU heap ({mb} MB) was {why}: it is watched as any memory from now on ({how})"),
        None => tracing::debug!("the title's GPU heap ({mb} MB) was {why}"),
    }
}

#[cfg(test)]
thread_local! {
    /// [`switch_on`], for what this thread does.
    pub(crate) static UNWATCHED_IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The tests that keep a heap (there is one at a time) take turns.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The title reserved `[at, at + size)` with these arguments of `XMemVirtualAlloc` (`kind` as the host was asked,
/// `flags` and `protect` the title's): kept if it is the GPU heap (said, at info level when the switch is set);
/// any other reservation over the kept one gives it back.
pub fn reserved(at: usize, size: usize, kind: u32, flags: u64, protect: u32) {
    if !is_gpu_heap(kind, flags, protect) {
        let end = at.saturating_add(size);
        let k = KEPT.load(Acquire);
        if size != 0 && unpack(k).is_some_and(|(start, last)| at < last && start < end) {
            give_back(k, "reserved over");
        }
        return;
    }
    let packed = pack(at, size);
    if packed == 0 {
        return;
    }
    let before = KEPT.swap(packed, AcqRel);
    // (No address: the lines can be posted as they are.)
    let mb = size >> 20;
    // One at a time, as the model has it: one kept before is watched as any memory from now on.
    if let Some((start, end)) = unpack(before).filter(|_| before != packed) {
        let was = (end - start) >> 20;
        match set_by() {
            Some(how) => tracing::info!(
                "the title reserved another GPU heap ({mb} MB): the one kept before ({was} MB) is watched as any memory from \
                 now on ({how})"
            ),
            None => tracing::debug!("the title reserved another GPU heap ({mb} MB): the one kept before ({was} MB) is let go"),
        }
    }
    match set_by() {
        Some(how) => tracing::info!(
            "the title's GPU heap ({mb} MB: XMem flags 0x23, protection 0x2404, views of the pages the title maps) is left \
             unwatched: a refresh there asks neither the kernel nor the guards, the write journal answers, and what we write \
             or map there ourselves still marks its pages written ({how})"
        ),
        None => tracing::debug!("the title's GPU heap ({mb} MB) is known; LEONIDA_GPU_HEAP_UNWATCHED=1 would leave it unwatched"),
    }
}

/// The title frees or decommits `[at, at + len)`, or with no length the allocation at `at` (`crate::watch`'s
/// `title_memory_freed`): if that meets the kept heap, it is given back, and watched as any memory from then on.
pub(crate) fn freed(at: usize, len: usize) {
    let k = KEPT.load(Acquire);
    let Some((start, end)) = unpack(k) else {
        return;
    };
    let meets = if len == 0 { start <= at && at < end } else { at < end && start < at.saturating_add(len) };
    if meets {
        give_back(k, "freed");
    }
}

/// Whether `[start, end)` lies wholly in the GPU heap and the switch is on now: the journal answers for it.
pub(crate) fn left_unwatched(start: usize, end: usize) -> bool {
    start < end && kept().is_some_and(|(from, to)| from <= start && end <= to) && switch_on()
}

/// The part of `[at, at + len)` in the GPU heap, if the switch is on now and there is one.
pub(crate) fn unwatched_part(at: usize, len: usize) -> Option<(usize, usize)> {
    let (start, end) = kept()?;
    let (from, to) = (at.max(start), at.saturating_add(len).min(end));
    (from < to && switch_on()).then_some((from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATCHED_KIND: u32 = 0x20_2000;

    /// The heap kept for a test at `[at, at + len)`, given back when dropped.
    struct Kept(usize, usize);

    impl Kept {
        fn at(at: usize, len: usize) -> Kept {
            reserved(at, len, GPU_HEAP.0, GPU_HEAP.1, GPU_HEAP.2);
            Kept(at, len)
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            freed(self.0, self.1);
        }
    }

    fn on(on: bool) {
        UNWATCHED_IN_TEST.set(on);
    }

    #[test]
    fn the_gpu_heap_is_told_by_its_three_values() {
        assert!(is_gpu_heap(0x4_2000, 0x23, 0x2404));
        // The write-combined heap, as `xmem` passes it, and as the title asks.
        assert!(!is_gpu_heap(0x20_3000, 0x283, 0x2404));
        assert!(!is_gpu_heap(0x2000_3000, 0x283, 0x2404));
        // The 32-bit heap's write-combined parts; GPU read-write memory that is not write-combined.
        assert!(!is_gpu_heap(0x4_2000, 0x27, 0x2404));
        assert!(!is_gpu_heap(0x4_2000, 0x23, 0x2004));
        // Memory the kernel watches is no placeholder of views: not it.
        assert!(!is_gpu_heap(WATCHED_KIND | 0x4_0000, 0x23, 0x2404));
        assert!(!is_gpu_heap(WATCHED_KIND, 0x23, 0x2404));
    }

    /// Addresses no other test uses.
    const AT: usize = 0x7400_0000_0000;
    const LEN: usize = 16 * BLOCK;

    #[test]
    fn its_reservation_is_kept_until_given_back() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        on(true);
        let kept = Kept::at(AT, LEN);
        assert!(left_unwatched(AT, AT + LEN) && left_unwatched(AT + BLOCK + 8, AT + 2 * BLOCK));
        assert!(!left_unwatched(AT - 8, AT + 8) && !left_unwatched(AT + LEN - 8, AT + LEN + 8), "across an end");
        assert!(!left_unwatched(AT + LEN, AT + LEN + BLOCK), "outside");
        // Other reservations elsewhere change nothing; one over it gives it back.
        reserved(AT + LEN, BLOCK, WATCHED_KIND, 0x283, 0x2404);
        assert!(left_unwatched(AT, AT + LEN));
        reserved(AT + 4 * BLOCK, BLOCK, WATCHED_KIND, 0x3, 0x4);
        assert!(!left_unwatched(AT, AT + BLOCK), "reserved over: given back");
        // Kept again; freed elsewhere, nothing; the allocation at an address in it released, given back.
        reserved(AT, LEN, GPU_HEAP.0, GPU_HEAP.1, GPU_HEAP.2);
        freed(AT + LEN, 0);
        freed(AT - BLOCK, BLOCK);
        assert!(left_unwatched(AT, AT + LEN));
        freed(AT + 3 * BLOCK, 0);
        assert!(!left_unwatched(AT, AT + LEN), "freed: given back");
        reserved(AT, LEN, GPU_HEAP.0, GPU_HEAP.1, GPU_HEAP.2);
        freed(AT + LEN - 1, 2);
        assert!(!left_unwatched(AT, AT + LEN), "a range meeting its end freed");
        drop(kept);
        on(false);
    }

    #[test]
    fn its_ranges_are_left_unwatched_only_with_the_switch() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _kept = Kept::at(AT, LEN);
        on(false);
        assert!(!left_unwatched(AT, AT + BLOCK));
        assert_eq!(unwatched_part(AT - BLOCK, 2 * BLOCK), None);
        on(true);
        assert!(left_unwatched(AT, AT + BLOCK));
        assert_eq!(unwatched_part(AT - BLOCK, 2 * BLOCK), Some((AT, AT + BLOCK)));
        assert_eq!(unwatched_part(AT + LEN - 8, 100), Some((AT + LEN - 8, AT + LEN)));
        assert_eq!(unwatched_part(AT + LEN, 100), None);
        assert_eq!(unwatched_part(AT + 8, 0), None, "nothing written");
        on(false);
    }

    /// A free and a new heap's reservation at once: the free looked at the heap before, the new one is kept before
    /// the free gives the old one back. The new one stays kept.
    #[test]
    fn a_heap_kept_meanwhile_is_not_given_back_for_the_one_before() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        on(true);
        let _old = Kept::at(AT, LEN);
        let looked = KEPT.load(Acquire);
        let _new = Kept::at(AT + 2 * LEN, LEN);
        give_back(looked, "freed");
        assert!(left_unwatched(AT + 2 * LEN, AT + 3 * LEN), "the new heap is still kept");
        on(false);
    }

    #[test]
    fn a_reservation_not_on_blocks_is_kept_by_its_whole_blocks() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        on(true);
        let _kept = Kept::at(AT + 0x1000, LEN);
        assert!(!left_unwatched(AT + 0x1000, AT + BLOCK), "a block it holds in part");
        assert!(left_unwatched(AT + BLOCK, AT + LEN));
        assert!(!left_unwatched(AT + LEN, AT + LEN + 0x1000));
        on(false);
    }
}
