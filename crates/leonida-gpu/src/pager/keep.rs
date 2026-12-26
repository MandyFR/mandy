//! The streaming allocator's pages kept committed between two uses (`LEONIDA_STREAM_KEEP_COMMIT`, on; `0`: none, every
//! page given back goes to the system at once).
//!
//! The title gives streamed memory back and takes it again all the time. Each time its pages went to the system
//! (`VirtualFree`, on the title's thread, with every processor made to drop the range's addresses), came back at the
//! next hand-out (`VirtualAlloc`), and were cleared by the system one by one at the first write. Here a block given back
//! waits in a pool of its order ([`WarmPool`]) with its pages, and the next hand-out of that order takes it as it is:
//!
//! - **How much** goes by what the PC has left ([`warm_cap_for`]): 512 MiB; on a PC with more than 16 GiB of memory up to
//!   2 GiB, by a quarter of what commit and memory have past 8 GiB; 128 MiB with under 6 GiB of commit left (on a PC of
//!   16 GiB or less, of commit or memory), none under 3 GiB, and none while the layer gives its reserves back
//!   (`crate::ram`). `LEONIDA_ARENA_KEEP` is an upper limit in MiB. On the way down it goes back in steps
//!   ([`CAP_FALL`]), and what is given back meanwhile is not kept ([`Caps`]).
//! - **Which**: of the newest blocks of the order, the one whose pages fit best. One longer than the chunk keeps its
//!   tail, within a quarter of the cap; tails and kept blocks are not on the title's count.
//! - **Room**: a hand-out that finds no block makes room by giving back the kept blocks of one window
//!   ([`State::reclaim_window`]), then all of them, before it is refused; one Windows refuses pages for gives back all
//!   that is kept and asks again. What was refused before is refused now, and nothing else.
//! - **Off the locks**: the pages that do go back go after both locks are given back ([`finish_decommits`]), those side by
//!   side in one call; their block is free again once they are gone.
//!
//! No hand-out promises zeros, here or on the console: a kept block holds what it last held, as a small page's slots do.
//! A stale read finds that instead of failing.
// Adapted: see docs/credits.md.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::*;

/// The most bytes kept while the PC has room.
pub(super) const WARM_CAP_NORMAL: u64 = 512 << 20;
/// The same with less than [`HEADROOM_LOW`] left, and with less than
/// [`HEADROOM_CRITICAL`].
const WARM_CAP_LOW: u64 = 128 << 20;
const WARM_CAP_CRITICAL: u64 = 0;
const HEADROOM_LOW: u64 = 6 << 30;
const HEADROOM_CRITICAL: u64 = 3 << 30;
/// How long a sample of the PC's memory holds.
const HEADROOM_REFRESH: Duration = Duration::from_millis(250);
/// The pool may also take this share (1/4) of the commit and physical memory
/// left past [`KEEP_SPARE`], up to [`WARM_CAP_KEEP`], on a PC with more than
/// [`KEEP_INSTALLED`] of memory. Every other PC keeps
/// [`warm_cap_for_headroom`]'s caps, however much is free.
const KEEP_INSTALLED: u64 = 16 << 30;
const KEEP_SPARE: u64 = 8 << 30;
const KEEP_SHARE: u64 = 4;
const WARM_CAP_KEEP: u64 = 2 << 30;
/// Live blocks' kept tails take at most this share (1/4) of the cap, so they
/// cannot push the reusable blocks out of the pool.
const TAIL_SHARE: u64 = 4;
/// How many of an order's newest kept blocks are looked at for the best fit.
const FIT_SCAN: usize = 16;
/// What a falling cap gives back at most in one refresh, whoever does it: the
/// threads that stream and the sweep read the same cap. The cap waits for the
/// pool to be down at the last step, so no more than one step is ever left to
/// the next thread that gives something back. Blocks go whole, so the last
/// one of a step can pass it.
const CAP_FALL: u64 = 64 << 20;
/// Between two sweeps of one step, which scattered blocks do not finish.
const SWEEP_PAUSE: Duration = Duration::from_millis(16);
/// What must be left past a threshold before the cap rises over it again, so
/// pages just given back are not collected anew at the same threshold.
const CAP_RISE: u64 = 512 << 20;
/// How often a map that finds no room gives kept blocks back and tries again.
pub(super) const MAX_RECLAIM_RETRIES: usize = 2;

/// Which arena a batch belongs to ([`State::arena_gen`]).
pub(super) static ARENA_GEN: AtomicU64 = AtomicU64::new(0);
static WARM_CAP_CACHE: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_KEEP: AtomicU64 = AtomicU64::new(WARM_CAP_NORMAL);
static LAST_ADMIT: AtomicU64 = AtomicU64::new(WARM_CAP_NORMAL);

/// Test-only `(commit, physical)` left. Both `u64::MAX` (or
/// [`TestHeadroom::clear`]) means [`cached_caps`] samples the PC.
#[cfg(test)]
static TEST_HEADROOM: TestHeadroom = TestHeadroom::new();
#[cfg(test)]
struct TestHeadroom {
    commit: AtomicU64,
    physical: AtomicU64,
}
#[cfg(test)]
impl TestHeadroom {
    const fn new() -> Self {
        Self { commit: AtomicU64::new(u64::MAX), physical: AtomicU64::new(u64::MAX) }
    }
    fn set(&self, commit: u64, physical: u64) {
        self.commit.store(commit, Relaxed);
        self.physical.store(physical, Relaxed);
    }
    fn set_both(&self, headroom: u64) {
        self.set(headroom, headroom);
    }
    fn clear(&self) {
        self.commit.store(u64::MAX, Relaxed);
        self.physical.store(u64::MAX, Relaxed);
    }
    fn get(&self) -> Option<(u64, u64)> {
        let commit = self.commit.load(Relaxed);
        let physical = self.physical.load(Relaxed);
        (commit != u64::MAX || physical != u64::MAX).then_some((commit, physical))
    }
}

/// What is left in a test goes through [`Caps::next`] instead of deciding the cap.
#[cfg(test)]
static TEST_STEPS: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_INSTALLED: AtomicU64 = AtomicU64::new(u64::MAX);
/// `u64::MAX` defers to `LEONIDA_ARENA_KEEP`, `u64::MAX - 1` forces it unset.
#[cfg(test)]
static TEST_ARENA_KEEP: AtomicU64 = AtomicU64::new(u64::MAX);
#[cfg(test)]
const TEST_ARENA_KEEP_FROM_ENV: u64 = u64::MAX;
#[cfg(test)]
const TEST_ARENA_KEEP_UNSET: u64 = u64::MAX - 1;
/// The switch, and whether a block used again keeps its tail.
#[cfg(test)]
static TEST_KEEP: AtomicBool = AtomicBool::new(true);
#[cfg(test)]
static TEST_TAILS: AtomicBool = AtomicBool::new(true);

/// Whether streamed pages stay committed between two uses while the PC has
/// room (`LEONIDA_STREAM_KEEP_COMMIT`, on where unset). Off: none does, as
/// before the switch.
pub(super) fn keep_commit() -> bool {
    #[cfg(test)]
    {
        TEST_KEEP.load(Relaxed)
    }
    #[cfg(not(test))]
    {
        crate::perf_flags::stream_keep_commit()
    }
}

/// Always, but for the tests that give a tail back.
fn keep_tails() -> bool {
    #[cfg(test)]
    {
        TEST_TAILS.load(Relaxed)
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// The pool's cap for the commit and physical memory left. On a PC with at
/// most [`KEEP_INSTALLED`] (or not known) of memory both must be loose: the
/// tighter decides, so a large page file cannot hide a lack of memory. Larger
/// ones go by commit alone.
fn warm_cap_for_headroom(headroom: Option<(u64, u64)>, installed: Option<u64>) -> u64 {
    let Some((commit, physical)) = headroom else {
        return WARM_CAP_NORMAL;
    };
    let h = if small_host(installed) { commit.min(physical) } else { commit };
    if h < HEADROOM_CRITICAL {
        WARM_CAP_CRITICAL
    } else if h < HEADROOM_LOW {
        WARM_CAP_LOW
    } else {
        WARM_CAP_NORMAL
    }
}

/// The PC's physical memory in bytes, None if it cannot be told. Windows
/// leaves out what the firmware reserves, so 16 GiB installed reads as less.
fn installed_memory() -> Option<u64> {
    static BYTES: OnceLock<Option<u64>> = OnceLock::new();
    *BYTES.get_or_init(crate::ram::installed)
}

/// At most 16 GiB of memory, or not known.
fn small_host(installed: Option<u64>) -> bool {
    installed.is_none_or(|bytes| bytes <= KEEP_INSTALLED)
}

/// The pool's cap for the PC's memory and what is left of it and of commit.
fn warm_cap_for(installed: Option<u64>, headroom: Option<(u64, u64)>) -> u64 {
    let cap = warm_cap_for_headroom(headroom, installed);
    if cap < WARM_CAP_NORMAL || small_host(installed) {
        return cap;
    }
    // Both, as kept pages are resident: a large page file is no spare RAM.
    let spare = headroom.map_or(0, |(commit, physical)| commit.min(physical).saturating_sub(KEEP_SPARE));
    (cap + spare / KEEP_SHARE).min(WARM_CAP_KEEP) & !(PAGE as u64 - 1)
}

/// The upper limit `LEONIDA_ARENA_KEEP` (MiB) sets, where it is set. Unset
/// keeps [`warm_cap_for`]'s caps.
fn configured_warm_cap() -> Option<u64> {
    #[cfg(test)]
    {
        let hook = TEST_ARENA_KEEP.load(Relaxed);
        if hook == TEST_ARENA_KEEP_UNSET {
            return None;
        }
        if hook != TEST_ARENA_KEEP_FROM_ENV {
            return Some(hook);
        }
    }
    static LIMIT: OnceLock<Option<u64>> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("LEONIDA_ARENA_KEEP")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|mb| mb.saturating_mul(1 << 20))
    })
}

/// `cap` under the limit set by hand, where there is one.
fn cap_warm_pool(cap: u64, limit: Option<u64>) -> u64 {
    limit.map_or(cap, |limit| cap.min(limit))
}

/// The pool's two limits. While the cap falls, `keep` comes down in steps
/// and `admit` is already where it is going: what is given back meanwhile does
/// not refill what the steps give back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Caps {
    /// Blocks and tails past this are given back.
    pub(super) keep: u64,
    /// A block given back that would take the pool past this is not kept.
    admit: u64,
}

impl Caps {
    fn flat(cap: u64) -> Self {
        Self { keep: cap, admit: cap }
    }

    fn last() -> Self {
        Self { keep: LAST_KEEP.load(Relaxed), admit: LAST_ADMIT.load(Relaxed) }
    }

    fn store(self) {
        LAST_KEEP.store(self.keep, Relaxed);
        LAST_ADMIT.store(self.admit, Relaxed);
    }

    /// The limits after `self`, for `held` bytes kept now (`None`: the
    /// allocator is busy): down to `target` in steps, up only to `risen`, the
    /// cap with [`CAP_RISE`] less memory left.
    fn settle(self, held: Option<u64>, target: u64, risen: u64) -> Self {
        let admit = if target < self.admit { target } else { self.admit.max(risen) };
        let keep = if target >= self.keep {
            self.keep.max(admit)
        } else if let Some(held) = held.filter(|&held| held <= self.keep) {
            // From what is there, so an unused cap costs no time.
            target.max(held.saturating_sub(CAP_FALL) & !(PAGE as u64 - 1))
        } else {
            // The last step is not done, or not known to be.
            self.keep
        };
        Self { keep, admit }
    }

    /// The next limits for the PC's memory now. `giving`: the layer gives
    /// back its reserves (`crate::ram`), whatever the PC's memory. Other PCs
    /// with more than [`KEEP_INSTALLED`] follow what they have left at once.
    fn next(self, held: Option<u64>, giving: bool, installed: Option<u64>, headroom: Option<(u64, u64)>) -> Self {
        let cap = |headroom| if giving { 0 } else { warm_cap_for(installed, headroom) };
        let target = cap(headroom);
        if !giving && !small_host(installed) {
            return Self::flat(target);
        }
        let less =
            |(commit, physical): (u64, u64)| (commit.saturating_sub(CAP_RISE), physical.saturating_sub(CAP_RISE));
        self.settle(held, target, cap(headroom.map(less)))
    }
}

/// What the pool holds, as a falling cap counts it: tails have a share of the
/// cap, so many of them are as good as a pool of that share. No more than a
/// cap says once [`State::enforce_cap`] is done with it. None while the
/// allocator is busy.
fn held_for_cap() -> Option<u64> {
    let guard = STATE.try_lock().ok()?;
    Some(guard.as_ref().map_or(0, |st| st.kept().max(st.tail_bytes.saturating_mul(TAIL_SHARE))))
}

/// Samples the PC's cap, reusing the last sample between refreshes.
fn sample_caps() -> Caps {
    if let Ok(mut checked) = WARM_CAP_CACHE.try_lock() {
        let now = Instant::now();
        if checked.is_none_or(|last| now.saturating_duration_since(last) >= HEADROOM_REFRESH) {
            Caps::last()
                .next(held_for_cap(), crate::ram::giving(), installed_memory(), crate::heaps::ram_left())
                .store();
            *checked = Some(now);
        }
    }
    Caps::last()
}

/// Sampled before either of the allocator's locks is taken. A thread that
/// meets another there takes the last sample instead of waiting on a system
/// query. What a test sets goes through the same limit set by hand.
pub(super) fn cached_caps() -> Caps {
    if !keep_commit() {
        return Caps::flat(0);
    }
    #[cfg(test)]
    let caps = match TEST_HEADROOM.get() {
        Some(headroom) => {
            let installed = TEST_INSTALLED.load(Relaxed);
            let installed = (installed != u64::MAX).then_some(installed);
            if TEST_STEPS.load(Relaxed) {
                // Every call is a refresh.
                let caps = Caps::last().next(held_for_cap(), false, installed, Some(headroom));
                caps.store();
                caps
            } else {
                Caps::flat(warm_cap_for(installed, Some(headroom)))
            }
        }
        None => sample_caps(),
    };
    #[cfg(not(test))]
    let caps = sample_caps();
    let limit = configured_warm_cap();
    Caps { keep: cap_warm_pool(caps.keep, limit), admit: cap_warm_pool(caps.admit, limit) }
}

/// Committed pages on their way back to the system: a whole block's (`order`),
/// or a live block's tail.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingDecommit {
    page: u32,
    order: Option<usize>,
    committed: u32,
}

impl PendingDecommit {
    /// The pages nothing else can hold: a whole block's, or just a tail's.
    fn span(&self) -> u32 {
        self.order.map_or(self.committed, |order| 1 << order)
    }
}

/// Decommits `items`, leaving 0 committed pages in those that were. Those side
/// by side share a call, as each call flushes every processor's TLB.
fn decommit_items(base: usize, items: &mut [PendingDecommit]) {
    items.sort_unstable_by_key(|item| item.page);
    for run in items.chunk_by_mut(|a, b| a.page + a.span() == b.page) {
        let [first, .., last] = &*run else { continue };
        let (page, span) = (first.page, last.page + last.committed - first.page);
        let committed = run.iter().map(|item| item.committed).sum();
        if State::decommit_at(base, page, span, committed) {
            run.iter_mut().for_each(|item| item.committed = 0);
        }
    }
    // The rest, and each block of a run the system refused.
    for item in items.iter_mut().filter(|item| item.committed != 0) {
        if State::decommit_at(base, item.page, item.committed, item.committed) {
            item.committed = 0;
        }
    }
}

/// What goes back once both locks are given back.
pub(super) struct PendingBatch {
    base: usize,
    arena_gen: u64,
    items: Vec<PendingDecommit>,
    /// Of them, bytes a cap that came down gives back.
    relief: u64,
}

/// The blocks kept, by order, oldest first.
#[derive(Default)]
pub(super) struct WarmPool {
    by_order: [VecDeque<WarmBlock>; MAX_ORDER + 1],
    next_age: u64,
    bytes: u64,
}

struct WarmBlock {
    page: u32,
    committed: u32,
    age: u64,
}

impl WarmPool {
    fn push(&mut self, page: u32, order: usize, committed: u32) {
        debug_assert!((1..=1 << order).contains(&committed));
        self.by_order[order].push_back(WarmBlock { page, committed, age: self.next_age });
        self.next_age += 1;
        self.bytes += u64::from(committed) * PAGE as u64;
    }

    /// Of an order's newest blocks, the one whose committed pages fit
    /// `needed` best: the shortest that covers it, else the longest. The
    /// newest of equals.
    fn pop_fitting(&mut self, order: usize, needed: u32) -> Option<WarmBlock> {
        let blocks = &mut self.by_order[order];
        let (i, _) = blocks.iter().enumerate().rev().take(FIT_SCAN).min_by_key(|(_, b)| {
            let short = needed.saturating_sub(b.committed);
            (short, b.committed)
        })?;
        let block = blocks.remove(i)?;
        self.bytes -= u64::from(block.committed) * PAGE as u64;
        Some(block)
    }

    fn evict_oldest(&mut self, pending: &mut Vec<PendingDecommit>) -> bool {
        // Only the 21 queue heads can be oldest, independent of pool size.
        let Some((_, order)) =
            self.by_order.iter().enumerate().filter_map(|(order, q)| Some((q.front()?.age, order))).min()
        else {
            return false;
        };
        let Some(block) = self.by_order[order].pop_front() else { return false };
        self.bytes -= u64::from(block.committed) * PAGE as u64;
        pending.push(PendingDecommit { page: block.page, order: Some(order), committed: block.committed });
        add(WARM_EVICTED, 1);
        true
    }

    fn evict_over(&mut self, cap: u64, pending: &mut Vec<PendingDecommit>) {
        while self.bytes > cap {
            if !self.evict_oldest(pending) {
                break;
            }
        }
    }
}

/// Gives a batch back to the system outside both locks, then takes the
/// allocator's for a moment to free its blocks.
pub(super) fn finish_decommits(batch: Option<PendingBatch>) {
    let Some(mut batch) = batch else {
        return;
    };
    // Record the remaining committed prefix in place. Only a successful
    // whole-block decommit can transfer ownership back to the buddy.
    decommit_items(batch.base, &mut batch.items);
    if batch.relief != 0 {
        let left: u64 = batch.items.iter().map(|i| u64::from(i.committed) * PAGE as u64).sum();
        crate::ram::gave(crate::ram::Source::KeptPages, batch.relief.saturating_sub(left));
    }
    let mut g = state();
    // (Never another arena in a run: the title opens one.)
    let Some(st) = g.as_mut().filter(|s| s.arena_gen == batch.arena_gen && s.base == batch.base) else { return };
    for item in batch.items {
        if let Some(order) = item.order {
            if item.committed == 0 {
                st.buddy.give(item.page, order);
                continue;
            }
        } else if let Some((page, order, prefix)) = st.trimming.remove(&item.page).flatten() {
            // The prefix was given back while its tail was on its way.
            // Reunite it with any tail still committed before it is used
            // again.
            st.give(page, order, prefix + item.committed);
            // The thread that gave it back enforced its cap without this
            // block. Use the current cap, and leave what goes for later.
            st.enforce_cap(st.warm_cap);
            continue;
        }
        if item.committed != 0 {
            st.pending_decommits.push(item);
        }
    }
}

/// The bytes kept, those of live blocks' tails among them, and the cap, at the
/// last hand-out or release: read by the report without the allocator's lock.
static FIGURES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(super) fn figures() -> [u64; 3] {
    FIGURES.each_ref().map(|n| n.load(Relaxed))
}

/// Bytes kept for reuse, None while the allocator is busy (for the log).
pub(crate) fn kept_bytes() -> Option<u64> {
    let guard = STATE.try_lock().ok()?;
    Some(guard.as_ref().map_or(0, State::kept))
}

/// Gives back what is kept for reuse while the PC is short of memory, on a
/// thread of its own: the title may be in a menu and stream nothing, and the
/// decommits take milliseconds. Called by `crate::ram` at each look that gives
/// the layer's reserves back.
pub(crate) fn reclaim_kept() {
    use std::sync::mpsc;
    if !keep_commit() {
        return;
    }
    static WORKER: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("leonida-stream-trim".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    // One step of the cap a refresh, as on the streaming threads.
                    while crate::ram::giving() {
                        let caps = cached_caps();
                        std::thread::sleep(match sweep_kept(caps) {
                            Some(0) => break,
                            Some(held) if held > caps.keep => SWEEP_PAUSE,
                            _ => HEADROOM_REFRESH,
                        });
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    if let Some(tx) = worker {
        let _ = tx.try_send(());
    }
}

/// Brings what is kept nearer to `caps`. Returns what is left, as
/// [`held_for_cap`] counts it.
fn sweep_kept(caps: Caps) -> Option<u64> {
    sweep_to(|st| {
        st.set_caps(caps);
        caps.keep
    })
}

/// Brings what is kept under the cap `cap` says, in at most 16 decommits.
/// Skips a busy allocator.
fn sweep_to(cap: impl FnOnce(&mut State) -> u64) -> Option<u64> {
    let pending = {
        let mut guard = STATE.try_lock().ok()?;
        let Some(st) = guard.as_mut() else { return Some(0) };
        let cap = cap(st);
        st.enforce_cap_within(cap, 16);
        st.take_pending_up_to(16)
    };
    finish_decommits(pending);
    held_for_cap()
}

/// How one map's hand-out goes.
#[derive(Default)]
pub(super) struct Attempt {
    /// Kept blocks may be given back for room, and the map tried again.
    allow_reclaim: bool,
    used_warm: bool,
    /// The classes whose resting slots were looked at ([`State::settle_slots`]).
    pub(super) settled: [bool; 2],
    /// A small page was refused for the title's budget.
    pub(super) over_budget: bool,
}

impl Attempt {
    pub(super) fn new(allow_reclaim: bool) -> Attempt {
        Attempt { allow_reclaim, ..Attempt::default() }
    }
}

/// Why a chunk got nothing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TakeError {
    /// Refused, and counted where it is known why.
    Refused,
    /// Tried again once kept pages went back: the kept blocks in the way of a
    /// block of this order, or all that is kept, where the system had no
    /// pages to give.
    ReclaimAndRetry(Option<usize>),
}

/// Whether a block given back may be kept ([`Caps`]).
#[derive(Clone, Copy)]
struct Admission {
    cap: u64,
    admit: u64,
    tails: u64,
}

impl Admission {
    fn falling(self) -> bool {
        self.admit < self.cap
    }

    fn refuses(self, warm: u64, committed: u32) -> bool {
        let bytes = u64::from(committed) * PAGE as u64;
        bytes > self.cap || self.falling() && warm + self.tails + bytes > self.admit
    }
}

impl State {
    pub(super) fn take_pending(&mut self) -> Option<PendingBatch> {
        self.take_pending_up_to(usize::MAX)
    }

    fn take_pending_up_to(&mut self, limit: usize) -> Option<PendingBatch> {
        if self.pending_decommits.is_empty() {
            return None;
        }
        let items = if self.pending_decommits.len() <= limit {
            std::mem::take(&mut self.pending_decommits)
        } else {
            self.pending_decommits.drain(..limit).collect()
        };
        for item in &items {
            if item.order.is_none() {
                self.trimming.insert(item.page, None);
            }
        }
        Some(PendingBatch {
            base: self.base,
            arena_gen: self.arena_gen,
            items,
            relief: std::mem::take(&mut self.relief),
        })
    }

    /// Absorbs a tail not yet on its way (a map undone), or one the system
    /// refused, into its block given back.
    fn absorb_pending_tail(&mut self, page: u32, order: usize, committed: u32) -> u32 {
        if committed == 1 << order {
            return committed;
        }
        let Some(tail_start) = page.checked_add(committed) else {
            return committed;
        };
        let block_end = page.saturating_add(1u32 << order);
        let Some(idx) = self.pending_decommits.iter().position(|item| {
            item.order.is_none()
                && item.page == tail_start
                && item.page.checked_add(item.committed).is_some_and(|end| end <= block_end)
        }) else {
            return committed;
        };
        let tail = self.pending_decommits.swap_remove(idx);
        committed.saturating_add(tail.committed)
    }

    /// [`State::give`] with pages kept. Never keeps, decommits or hands out
    /// again a block a storage read still writes.
    pub(super) fn give_kept(&mut self, page: u32, order: usize, committed: u32) {
        // A tail on its way can go while its block is given back. Never let
        // a growing reuse race `VirtualFree` on that same tail.
        if committed < 1 << order
            && let Some(prefix) = self.trimming.get_mut(&(page + committed))
        {
            *prefix = Some((page, order, committed));
            return;
        }
        let committed = self.absorb_pending_tail(page, order, committed);
        if self.written(page, order) {
            self.resting.push((page, order, committed));
            add(RESTED, 1);
        } else if self.admission().refuses(self.warm.bytes, committed) {
            self.pending_decommits.push(PendingDecommit { page, order: Some(order), committed });
        } else {
            self.warm.push(page, order, committed);
        }
    }

    /// Bytes kept for reuse: kept blocks and live blocks' tails.
    fn kept(&self) -> u64 {
        self.warm.bytes + self.tail_bytes
    }

    fn admission(&self) -> Admission {
        Admission { cap: self.warm_cap, admit: self.admit, tails: self.tail_bytes }
    }

    /// Takes a sample's limits. What was kept was under the last one, so what
    /// is past this one is there because the cap came down.
    pub(super) fn set_caps(&mut self, caps: Caps) {
        (self.warm_cap, self.admit) = (caps.keep, caps.admit);
        let short = caps.keep < WARM_CAP_NORMAL || caps.admit < caps.keep;
        self.over = if short { self.kept().saturating_sub(caps.keep) } else { 0 };
    }

    /// Brings what is kept for reuse under `cap`: live blocks' tails past
    /// their share go, then the oldest kept blocks.
    pub(super) fn enforce_cap(&mut self, cap: u64) {
        self.enforce_cap_within(cap, usize::MAX);
    }

    /// As [`State::enforce_cap`], until `most` decommits are staged.
    fn enforce_cap_within(&mut self, cap: u64, most: usize) {
        let before = self.kept();
        self.trim_tails(cap / TAIL_SHARE, most.saturating_sub(self.pending_decommits.len()));
        while self.kept() > cap && self.pending_decommits.len() < most {
            if !self.warm.evict_oldest(&mut self.pending_decommits) {
                break;
            }
        }
        let relief = self.over.min(before - self.kept());
        self.over -= relief;
        self.relief += relief;
        for (figure, now) in FIGURES.iter().zip([self.kept(), self.tail_bytes, self.warm_cap]) {
            figure.store(now, Relaxed);
        }
    }

    /// Stages decommits of live blocks' tails, at most `calls` of them, until
    /// no more than `cap` bytes are kept. Nothing writes a tail: a block is
    /// only used again once no storage read writes any of it.
    fn trim_tails(&mut self, cap: u64, calls: usize) {
        if self.tail_bytes <= cap {
            return;
        }
        for (&page, b) in self.blocks.iter_mut().filter(|(_, b)| b.tail != 0).take(calls) {
            if self.tail_bytes <= cap {
                break;
            }
            let committed = std::mem::take(&mut b.tail);
            self.tail_bytes -= u64::from(committed) * PAGE as u64;
            self.pending_decommits.push(PendingDecommit { page: page + b.committed, order: None, committed });
        }
    }

    /// Makes room after a map met [`TakeError::ReclaimAndRetry`]: the kept
    /// blocks in the way at the `first` try, or where the map still does not
    /// fit, or no window can be cleared, all of them. For want of pages, all
    /// that is kept, live blocks' tails too.
    pub(super) fn make_room(&mut self, order: Option<usize>, first: bool) {
        match order {
            Some(order) if first && self.reclaim_window(order) => {}
            Some(_) => self.warm.evict_over(0, &mut self.pending_decommits),
            None => self.enforce_cap(0),
        }
    }

    /// The system gave no pages for a hand-out: it is tried again with what
    /// is kept given back, if anything is.
    fn no_pages(&self, attempt: &Attempt) -> TakeError {
        if attempt.allow_reclaim && (self.kept() != 0 || !self.pending_decommits.is_empty()) {
            TakeError::ReclaimAndRetry(None)
        } else {
            TakeError::Refused
        }
    }

    /// Makes room for a block of 2^`order` pages: gives back the kept blocks
    /// of the one aligned window that holds only kept and free pages, and of
    /// several the one with the least committed. False if there is none.
    fn reclaim_window(&mut self, order: usize) -> bool {
        let size = 1u32 << order;
        let window = |page: u32| page & !(size - 1);
        // Kept and committed pages by window.
        let mut windows = BTreeMap::<u32, (u32, u32)>::new();
        for (k, blocks) in self.warm.by_order.iter().enumerate() {
            for b in blocks {
                let w = windows.entry(window(b.page)).or_default();
                w.0 += (1u32 << k).min(size);
                w.1 += b.committed;
            }
        }
        let Some((&at, _)) = windows
            .iter()
            .filter(|&(&at, &(warm, _))| {
                let free: usize = self.buddy.free[..order]
                    .iter()
                    .enumerate()
                    .map(|(k, free)| free.range(at..at + size).count() << k)
                    .sum();
                warm as usize + free == size as usize
            })
            .min_by_key(|&(_, &(_, committed))| committed)
        else {
            return false;
        };
        for (k, blocks) in self.warm.by_order.iter_mut().enumerate() {
            blocks.retain(|b| {
                if window(b.page) != at {
                    return true;
                }
                self.warm.bytes -= u64::from(b.committed) * PAGE as u64;
                self.pending_decommits.push(PendingDecommit { page: b.page, order: Some(k), committed: b.committed });
                add(WARM_EVICTED, 1);
                false
            });
        }
        true
    }

    /// The resting blocks whose reads are done are kept, up to the pool's
    /// cap, but not in the place of what a falling cap gives back.
    pub(super) fn settle_kept(&mut self) {
        let (base, admission) = (self.base, self.admission());
        settle_resting(
            &mut self.resting,
            |page, order| Self::written_at(base, page, order),
            |page, order, committed| {
                if admission.falling() && admission.refuses(self.warm.bytes, committed) {
                    self.pending_decommits.push(PendingDecommit { page, order: Some(order), committed });
                } else {
                    self.warm.push(page, order, committed);
                }
            },
        );
    }

    /// The first page of a block of 2^`order` with `needed` pages committed,
    /// and the committed pages it keeps after those. (`order` is one of the
    /// buddy's.)
    pub(super) fn take_pages(
        &mut self,
        order: usize,
        needed: u32,
        attempt: &mut Attempt,
    ) -> Result<(u32, u32), TakeError> {
        self.settle();
        // A block that fits is used again at once, also when the cap falls.
        let hit = if keep_commit() { self.warm.pop_fitting(order, needed) } else { None };
        self.enforce_cap(self.warm_cap);
        if let Some(WarmBlock { page, committed, .. }) = hit {
            add(WARM_HITS, 1);
            attempt.used_warm = true;
            if committed < needed {
                if !self.commit(page + committed, needed - committed) {
                    self.pending_decommits.push(PendingDecommit { page, order: Some(order), committed });
                    return Err(self.no_pages(attempt));
                }
            } else if committed > needed {
                let tail = committed - needed;
                let bytes = self.tail_bytes + u64::from(tail) * PAGE as u64;
                if keep_tails() && bytes <= self.warm_cap / TAIL_SHARE && self.warm.bytes + bytes <= self.warm_cap {
                    return Ok((page, tail));
                }
                // Only the tail goes. The buddy's block still belongs to the
                // live prefix, unless the map is undone first.
                self.pending_decommits.push(PendingDecommit { page: page + needed, order: None, committed: tail });
            }
            return Ok((page, 0));
        }
        if keep_commit() {
            add(WARM_MISSES, 1);
        }
        let Some(page) = self.buddy.take(order) else {
            // An earlier chunk's kept block can itself be in the way.
            if attempt.allow_reclaim
                && (1u32 << order) <= self.pages
                && (attempt.used_warm
                    || self.warm.bytes != 0
                    || self.pending_decommits.iter().any(|p| p.order.is_some()))
            {
                return Err(TakeError::ReclaimAndRetry(Some(order)));
            }
            return Err(TakeError::Refused);
        };
        if !self.commit(page, needed) {
            self.buddy.give(page, order);
            return Err(self.no_pages(attempt));
        }
        Ok((page, 0))
    }
}

#[cfg(test)]
pub(super) mod tests;
