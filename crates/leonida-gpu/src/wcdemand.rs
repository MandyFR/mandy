//! The title's write-combined heap, committed as it is used.
//!
//! The title commits the whole heap at start (`xmem_init_memtype_heaps`,
//! the console's size for it) and its allocator hands out ranges of it;
//! an allocation that finds no room stops the title at a break. The
//! allocator keeps its books beside the heap, not in it, and takes and
//! frees through two entries of its class (`xmem_extheap_alloc_vfn`,
//! `xmem_extheap_free_vfn`).
//! Nothing of the title's needs a byte of the heap
//! outside a live allocation, and none relies on an allocation's memory
//! being cleared.
//!
//! So the heap is only reserved here ([`on_demand`], asked by
//! `XMemVirtualAlloc`), at a size no quality option reaches, and the two
//! entries are detoured: an allocation's pages are committed when the
//! allocator hands it out ([`allocated`]), and when it is freed the pages
//! no neighbour shares are given back ([`freeing`]). The process then
//! holds what the title has allocated, not the console's worst case.
//!
//! Two switches, both on by default (with `0` the paths above are as they were):
//! `LEONIDA_WC_KEEP` keeps the pages a free would give back committed, up to
//! an LRU budget in MiB, so that the next allocation over them asks the host
//! for nothing; `LEONIDA_WC_DEMAND_FAST` takes the commit of an allocation
//! out of the live allocations' lock.
//!
//! The pages are given back before the allocator hears of the free: until
//! then no other allocation can be handed their range, and one handed a
//! neighbouring range meanwhile commits its own pages again before its
//! caller has the address.
//!
//! On the console a freed range stays readable. A read or write of the
//! heap outside a live allocation (the title's after a free, or one of
//! ours of a buffer just released) faults here; the handler commits the
//! page and has the instruction run again, and the count is in the memory
//! line ([`figures`]).

use std::collections::BTreeMap;
use std::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, VirtualAlloc, VirtualFree};

/// The host's page.
const PAGE: usize = 4096;

/// The title's allocator object for the heap, 0 until [`arm`].
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
/// The heap's reservation and the protection its pages are committed with,
/// zeros until [`reserved`].
static RANGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PROTECT: AtomicUsize = AtomicUsize::new(0);
/// A live allocation and the eager-commit bytes credited to it in `COUNTS[0]`.
/// Credits are per range, so a shared page can be counted more than once.
struct LiveRange {
    len: usize,
    eager_commit_credit: u64,
    /// Which allocation at this address it is, so that a commit finished
    /// outside the lock credits only the one that asked for it (0 on the
    /// path that commits under the lock).
    generation: u64,
}

/// The live allocations by address, the generation the next one gets, and
/// the freed pages kept committed.
struct Live {
    ranges: BTreeMap<usize, LiveRange>,
    next: u64,
    kept: Kept,
}

impl Live {
    /// Tracks `(at, len)` as a new allocation, returning its generation. An
    /// allocation still at `at` loses its credit.
    fn add(&mut self, at: usize, len: usize, counters: &[AtomicU64; 8]) -> u64 {
        let generation = self.next;
        self.next = self.next.wrapping_add(1);
        let range = LiveRange {
            len,
            eager_commit_credit: 0,
            generation,
        };
        if let Some(old) = self.ranges.insert(at, range) {
            counters[0].fetch_sub(old.eager_commit_credit, Relaxed);
        }
        generation
    }

    /// Credits `bytes` to the allocation at `at` of `generation`, if it is
    /// still the one there.
    fn credit(
        &mut self,
        at: usize,
        generation: u64,
        bytes: u64,
        counters: &[AtomicU64; 8],
    ) -> bool {
        let Some(range) = self
            .ranges
            .get_mut(&at)
            .filter(|r| r.generation == generation)
        else {
            return false;
        };
        range.eager_commit_credit = bytes;
        let now = counters[0].fetch_add(bytes, Relaxed) + bytes;
        counters[1].fetch_max(now, Relaxed);
        true
    }
}

/// Live allocations by address. A live allocation protects its pages from
/// eviction even while an eager commit is underway; the kept pages' LRU is
/// under this same lock when `LEONIDA_WC_DEMAND_FAST` is on.
static LIVE: Mutex<Live> = Mutex::new(Live {
    ranges: BTreeMap::new(),
    next: 0,
    kept: Kept::new(),
});
/// Eager-commit credits for live ranges now and at most (a shared page may
/// count once per range), pages committed by the handler, and commits the
/// host refused; then, since [`figures`] last took them, the commits of
/// [`allocated`], nanoseconds in them, the decommits of [`freeing`] and
/// nanoseconds in them (each under the live allocations' lock, in every build).
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const COMMITS: usize = 4;
const COMMIT_NS: usize = 5;
const DECOMMITS: usize = 6;
const DECOMMIT_NS: usize = 7;
/// Frames presented when [`figures`] last took the per-frame counts.
static FIGURES_FRAME: AtomicU64 = AtomicU64::new(0);

/// Since the last minute line ([`report_minute`]), with `LEONIDA_WC_KEEP` or
/// `LEONIDA_WC_DEMAND_FAST` on: commits made and avoided, decommits made and
/// avoided (a free whose pages were kept), and an allocation's pages that
/// were all kept already counted in the avoided commits.
static MINUTE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const M_COMMITS: usize = 0;
const M_COMMITS_AVOIDED: usize = 1;
const M_DECOMMITS: usize = 2;
const M_DECOMMITS_AVOIDED: usize = 3;
/// Bytes kept committed now, as of the last change of the kept pages.
static KEPT_BYTES: AtomicUsize = AtomicUsize::new(0);
/// Milliseconds after the first count at which the last minute line went out.
static LAST_REPORT_MS: AtomicU64 = AtomicU64::new(0);
static STARTED: OnceLock<std::time::Instant> = OnceLock::new();

/// The detours on the allocator's entries are in place for the allocator
/// object at `allocator`: from now on the heap's reservation is not
/// committed. Call before the title runs.
pub fn arm(allocator: usize) {
    ALLOCATOR.store(allocator, Relaxed);
}

/// Whether a reservation with these arguments of `XMemVirtualAlloc` is the
/// heap's and is to be made without its commit.
pub fn on_demand(kind: u32, flags: u64, protect: u32) -> bool {
    ALLOCATOR.load(Relaxed) != 0 && crate::regions::is_wc_heap(kind, flags, protect)
}

/// The heap was reserved at `[base, base + len)`, its pages to be
/// committed with the host protection `protect`.
pub fn reserved(base: usize, len: usize, protect: u32) {
    // Read once here, before the handler is installed: the switches log.
    crate::perf_flags::wc_demand_fast();
    keep_budget_bytes();
    PROTECT.store(protect as usize, Relaxed);
    RANGE[1].store(base + len, Relaxed);
    RANGE[0].store(base, Release);
    install();
}

fn in_range(at: usize) -> bool {
    let base = RANGE[0].load(Relaxed);
    base != 0 && base <= at && at < RANGE[1].load(Relaxed)
}

fn live() -> std::sync::MutexGuard<'static, Live> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn page_up(at: usize) -> Option<usize> {
    at.checked_add(PAGE - 1).map(|end| end & !(PAGE - 1))
}

fn page_span(at: usize, len: usize) -> Option<(usize, usize)> {
    let end = at.checked_add(len.max(1))?;
    Some((at & !(PAGE - 1), page_up(end)?))
}

/// Tracks `(at, len)` in `live` before committing `[from, to)`, so a failed
/// commit still protects the allocation's range from a neighbour's free.
fn commit_and_track(
    live: &mut BTreeMap<usize, LiveRange>,
    committed: &AtomicU64,
    peak: &AtomicU64,
    at: usize,
    len: usize,
    commit: impl FnOnce(usize, usize) -> bool,
) -> bool {
    let len = len.max(1);
    let Some((from, to)) = page_span(at, len) else {
        return false;
    };
    if let Some(previous) = live.insert(
        at,
        LiveRange {
            len,
            eager_commit_credit: 0,
            generation: 0,
        },
    ) && previous.eager_commit_credit > 0
    {
        committed.fetch_sub(previous.eager_commit_credit, Relaxed);
    }
    if !commit(from, to - from) {
        return false;
    }
    let bytes = (to - from) as u64;
    live.get_mut(&at)
        .expect("the range was just inserted")
        .eager_commit_credit = bytes;
    let now = committed.fetch_add(bytes, Relaxed) + bytes;
    peak.fetch_max(now, Relaxed);
    true
}

/// Untracks `at` from `live`, subtracts its eager-committed bytes from
/// `committed`, and returns the `[from, to)` page range not shared by any
/// live neighbour.
fn untrack_and_decommit_range(
    live: &mut BTreeMap<usize, LiveRange>,
    committed: &AtomicU64,
    at: usize,
) -> Option<(usize, usize)> {
    let range = live.get(&at)?;
    let (span_from, span_to) = page_span(at, range.len)?;
    let below_end = live
        .range(..at)
        .next_back()
        .map_or(Some(0), |(&a, range)| a.checked_add(range.len))?;
    let below = page_up(below_end)?;
    let above = live
        .range((std::ops::Bound::Excluded(at), std::ops::Bound::Unbounded))
        .next()
        .map_or(usize::MAX, |(&a, _)| a);
    let from = span_from.max(below);
    let to = span_to.min(above & !(PAGE - 1));
    let range = live.remove(&at)?;
    if range.eager_commit_credit > 0 {
        committed.fetch_sub(range.eager_commit_credit, Relaxed);
    }
    Some((from, to))
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages
/// are committed before the caller has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let (fast, budget) = (crate::perf_flags::wc_demand_fast(), keep_budget_bytes());
    if !fast && budget == 0 {
        return allocated_under_lock(at, len);
    }
    allocated_on_demand(at, len, fast, budget);
    report_minute();
}

/// [`allocated`] with both switches off: the commit is made under the live
/// allocations' lock.
fn allocated_under_lock(at: usize, len: usize) {
    let mut live = live();
    let ok = commit_and_track(
        &mut live.ranges,
        &COUNTS[0],
        &COUNTS[1],
        at,
        len,
        |from, bytes| {
            let started = std::time::Instant::now();
            // SAFETY: pages of the heap's reservation; committing a committed page
            // leaves it as it is.
            let done = unsafe {
                VirtualAlloc(
                    from as *const _,
                    bytes,
                    MEM_COMMIT,
                    PROTECT.load(Relaxed) as u32,
                )
            };
            COUNTS[COMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
            COUNTS[COMMITS].fetch_add(1, Relaxed);
            !done.is_null()
        },
    );
    if !ok {
        commit_refused(at, len);
    }
}

/// Counts and logs an allocation whose pages could not be committed.
fn commit_refused(at: usize, len: usize) {
    COUNTS[3].fetch_add(1, Relaxed);
    if page_span(at, len.max(1)).is_none() {
        // The span overflows the address space: nothing was asked of the
        // system, so there is no OS error to report.
        tracing::error!(
            at = format_args!("{at:#x}"),
            len,
            "write-combined heap: an allocation's page span overflows, its pages were not committed"
        );
    } else {
        let error = std::io::Error::last_os_error();
        tracing::error!(at = format_args!("{at:#x}"), len, %error, "write-combined heap: an allocation's pages could not be committed");
    }
}

/// [`allocated`] with `LEONIDA_WC_KEEP` (`budget` bytes, 0 for off) and/or
/// `LEONIDA_WC_DEMAND_FAST` (`fast`) on.
fn allocated_on_demand(at: usize, len: usize, fast: bool, budget: usize) {
    let Some((from, to)) = page_span(at, len.max(1)) else {
        return commit_refused(at, len);
    };
    let len = len.max(1);
    let mut state = Some(live());
    let active = state.as_mut().expect("live lock acquired");
    let generation = active.add(at, len, &COUNTS);
    // Pages a free kept committed serve it with no host call.
    if budget != 0 {
        let all = with_kept(fast, &mut active.kept, |kept| {
            kept.take(from, to);
            kept.all(from, to)
        });
        if all {
            active.credit(at, generation, (to - from) as u64, &COUNTS);
            MINUTE[M_COMMITS_AVOIDED].fetch_add(1, Relaxed);
            return;
        }
    }
    if fast {
        // Free and trim cannot decommit pages reached by this live entry.
        // The allocator only hands the caller its address after we return.
        drop(state.take());
    }
    let started = std::time::Instant::now();
    // SAFETY: pages of the heap's reservation; committing a committed page
    // leaves it as it is.
    let done = unsafe {
        VirtualAlloc(
            from as *const _,
            to - from,
            MEM_COMMIT,
            PROTECT.load(Relaxed) as u32,
        )
    };
    COUNTS[COMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    COUNTS[COMMITS].fetch_add(1, Relaxed);
    MINUTE[M_COMMITS].fetch_add(1, Relaxed);
    if done.is_null() {
        return commit_refused(at, len);
    }
    let mut state = state.unwrap_or_else(live);
    if state.credit(at, generation, (to - from) as u64, &COUNTS) && budget != 0 {
        with_kept(fast, &mut state.kept, |kept| kept.mark(from, to, true));
    }
}

/// The allocator object `allocator` is about to free the allocation at
/// `at`: the pages no live neighbour shares are given back, or kept up to
/// the LRU budget when `LEONIDA_WC_KEEP` is on.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let (fast, budget) = (crate::perf_flags::wc_demand_fast(), keep_budget_bytes());
    freeing_pages(at, fast, budget);
    if fast || budget != 0 {
        report_minute();
    }
}

fn freeing_pages(at: usize, fast: bool, budget: usize) {
    let mut state = live();
    let Live { ranges, kept, .. } = &mut *state;
    let Some((from, to)) = untrack_and_decommit_range(ranges, &COUNTS[0], at) else {
        return;
    };
    if from >= to {
        return;
    }
    if budget != 0 {
        with_kept(fast, kept, |kept| {
            keep_range(kept, ranges, from, to, budget.min(KEEP_MOST.load(Relaxed)))
        });
        MINUTE[M_DECOMMITS_AVOIDED].fetch_add(1, Relaxed);
        return;
    }
    decommit(from, to);
}

/// Gives the whole pages `[from, to)` back to the host.
fn decommit(from: usize, to: usize) {
    let started = std::time::Instant::now();
    // SAFETY: whole pages of the heap's reservation that no live
    // allocation reaches; the allocator has not freed the range yet,
    // so none is handed it meanwhile.
    unsafe { VirtualFree(from as *mut _, to - from, MEM_DECOMMIT) };
    COUNTS[DECOMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    COUNTS[DECOMMITS].fetch_add(1, Relaxed);
    MINUTE[M_DECOMMITS].fetch_add(1, Relaxed);
}

/// Once a minute at most, with a switch on, as allocations and frees go by:
/// one INFO line with the host commits and decommits made and avoided since
/// the last one, and the bytes kept committed.
fn report_minute() {
    let now = STARTED
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64;
    let last = LAST_REPORT_MS.load(Relaxed);
    if now.saturating_sub(last) < 60_000
        || LAST_REPORT_MS
            .compare_exchange(last, now, Relaxed, Relaxed)
            .is_err()
    {
        return;
    }
    let [commits, commits_avoided, decommits, decommits_avoided] =
        std::array::from_fn(|i| MINUTE[i].swap(0, Relaxed));
    tracing::info!(
        commits,
        commits_avoided,
        decommits,
        decommits_avoided,
        kept_mb = KEPT_BYTES.load(Relaxed) >> 20,
        "write-combined heap, last minute: host commits made and avoided, decommits made and avoided (a free whose pages were kept)"
    );
}

/// Per-range eager-commit credits for live allocations now and at most (a
/// page shared by allocations is counted once for each range), pages the
/// handler committed for an access outside a live allocation, and commits
/// the host refused; then per frame since the last call, commits, milliseconds
/// in them, decommits and milliseconds in them. These diagnostic credits are
/// not a unique-page total or a budget measurement. `None` while the heap is
/// the title's own commit.
pub(crate) fn figures() -> Option<([u64; 4], [f64; 4])> {
    if RANGE[0].load(Relaxed) == 0 {
        return None;
    }
    let now = crate::queue::presented();
    let frames = now.saturating_sub(FIGURES_FRAME.swap(now, Relaxed)).max(1) as f64;
    let per_frame = [COMMITS, COMMIT_NS, DECOMMITS, DECOMMIT_NS].map(|i| {
        let n = COUNTS[i].swap(0, Relaxed) as f64 / frames;
        if i == COMMIT_NS || i == DECOMMIT_NS {
            n / 1e6
        } else {
            n
        }
    });
    Some((std::array::from_fn(|i| COUNTS[i].load(Relaxed)), per_frame))
}

fn parse_keep_budget(raw: Option<&str>) -> usize {
    let mib = match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => 0,
        None | Some("" | "1" | "on" | "true" | "yes") => 64,
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|&mib| mib >= 2)
            .map_or(0, |mib| mib.min(256)),
    };
    (mib as usize) << 20
}

/// Bytes of freed pages kept committed at most (`LEONIDA_WC_KEEP`): 64 MiB,
/// or the number of MiB it says, from 2 to 256; 0 turns it off.
fn keep_budget_bytes() -> usize {
    static BUDGET: OnceLock<usize> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let raw = std::env::var("LEONIDA_WC_KEEP").ok();
        let budget = parse_keep_budget(raw.as_deref());
        tracing::info!(
            on = budget != 0,
            budget_mb = budget >> 20,
            "write-combined heap: freed pages kept committed up to an LRU budget to avoid commit and decommit calls (LEONIDA_WC_KEEP)"
        );
        budget
    })
}

/// The most kept while the PC is short of memory, below [`keep_budget_bytes`]
/// ([`relieve`]).
static KEEP_MOST: AtomicUsize = AtomicUsize::new(usize::MAX);
/// What one step of [`relieve`] gives back, under the live allocations' lock
/// (whole ranges: the last one of a step can pass it), and the steps a second.
const RELIEF_STEP: usize = 4 << 20;
const RELIEF_STEPS: usize = 8;

/// Once a second on `crate::ram`'s thread: while the PC is short of memory
/// (`give`) no freed page is kept, and those kept go in steps, each a lock of
/// its own.
pub(crate) fn relieve(give: bool) {
    KEEP_MOST.store(if give { 0 } else { usize::MAX }, Relaxed);
    if !give || keep_budget_bytes() == 0 || RANGE[0].load(Relaxed) == 0 {
        return;
    }
    let fast = crate::perf_flags::wc_demand_fast();
    for _ in 0..RELIEF_STEPS {
        let before = KEPT_BYTES.load(Relaxed);
        if before == 0 {
            return;
        }
        {
            let mut state = live();
            let Live { ranges, kept, .. } = &mut *state;
            with_kept(fast, kept, |kept| step_down(kept, ranges));
        }
        let gone = before.saturating_sub(KEPT_BYTES.load(Relaxed));
        crate::ram::gave(crate::ram::Source::FreedPages, gone as u64);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// One step of [`relieve`], the oldest kept ranges first.
fn step_down(kept: &mut Kept, live: &BTreeMap<usize, LiveRange>) {
    let budget = kept.bytes.saturating_sub(RELIEF_STEP);
    trim_to(kept, live, budget);
}

/// The kept ranges, under the live allocations' lock always (that lock
/// first, then this).
struct Kept {
    /// The reservation's start, 0 until [`Kept::reserve`].
    base: usize,
    /// Pages of the reservation known committed, a bit each from its start.
    bits: Vec<u64>,
    /// Kept ranges by start: end and age.
    ranges: BTreeMap<usize, (usize, u64)>,
    /// The same by age: (age, start).
    ages: std::collections::BTreeSet<(u64, usize)>,
    bytes: usize,
    next: u64,
}

/// The kept pages when the commit is not made off the lock
/// (`LEONIDA_WC_DEMAND_FAST` off): the LRU in [`Live`] is then not used.
static KEPT: Mutex<Kept> = Mutex::new(Kept::new());

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    let mut k = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    k.reserve(RANGE[0].load(Acquire), RANGE[1].load(Relaxed));
    k
}

/// Runs `work` on the kept pages: those in `inline` (under the live lock)
/// when `fast`, else the ones behind their own lock.
fn with_kept<T>(fast: bool, inline: &mut Kept, work: impl FnOnce(&mut Kept) -> T) -> T {
    let (out, bytes) = if fast {
        inline.reserve(RANGE[0].load(Acquire), RANGE[1].load(Relaxed));
        let out = work(inline);
        (out, inline.bytes)
    } else {
        let mut k = kept();
        let out = work(&mut k);
        (out, k.bytes)
    };
    KEPT_BYTES.store(bytes, Relaxed);
    out
}

impl Kept {
    const fn new() -> Kept {
        Kept {
            base: 0,
            bits: Vec::new(),
            ranges: BTreeMap::new(),
            ages: std::collections::BTreeSet::new(),
            bytes: 0,
            next: 0,
        }
    }

    /// Room for a bit per page of `[base, end)`, once.
    fn reserve(&mut self, base: usize, end: usize) {
        if !self.bits.is_empty() || end <= base {
            return;
        }
        self.base = base;
        self.bits = vec![0; ((end - base) / PAGE).div_ceil(64)];
    }

    /// Bit numbers of the pages of `[from, to)`.
    fn pages(&self, from: usize, to: usize) -> std::ops::Range<usize> {
        let most = self.bits.len() * 64;
        let page = |at: usize| (at.saturating_sub(self.base) / PAGE).min(most);
        page(from)..page(to)
    }

    fn mark(&mut self, from: usize, to: usize, on: bool) {
        for i in self.pages(from, to) {
            if on {
                self.bits[i / 64] |= 1 << (i % 64);
            } else {
                self.bits[i / 64] &= !(1 << (i % 64));
            }
        }
    }

    /// Whether every page of `[from, to)` is known committed.
    fn all(&self, from: usize, to: usize) -> bool {
        let mut pages = self.pages(from, to);
        from >= self.base
            && pages.len() == (to - from) / PAGE
            && pages.all(|i| self.bits[i / 64] >> (i % 64) & 1 != 0)
    }

    fn insert(&mut self, start: usize, end: usize, age: u64) {
        self.ranges.insert(start, (end, age));
        self.ages.insert((age, start));
        self.bytes += end - start;
    }

    /// Takes `[from, to)` out of the kept ranges (what is kept either side
    /// stays, with its age).
    fn take(&mut self, from: usize, to: usize) {
        let mut hit: Vec<(usize, usize, u64)> = Vec::new();
        if let Some((&s, &(e, age))) = self.ranges.range(..from).next_back()
            && e > from
        {
            hit.push((s, e, age));
        }
        hit.extend(
            self.ranges
                .range(from..to)
                .map(|(&s, &(e, age))| (s, e, age)),
        );
        for (s, e, age) in hit {
            self.ranges.remove(&s);
            self.ages.remove(&(age, s));
            self.bytes -= e - s;
            if s < from {
                self.insert(s, from, age);
            }
            if e > to {
                self.insert(to, e, age);
            }
        }
    }

    /// `[from, to)` kept, the youngest.
    fn keep(&mut self, from: usize, to: usize) {
        self.take(from, to);
        let age = self.next;
        self.next += 1;
        self.insert(from, to, age);
    }

    fn oldest(&mut self) -> Option<(usize, usize)> {
        let (_, start) = self.ages.pop_first()?;
        let (end, _) = self.ranges.remove(&start)?;
        self.bytes -= end - start;
        Some((start, end))
    }

    /// Past `budget`, the oldest kept ranges let go: those to decommit
    /// (marked not committed here), and how many a live allocation of
    /// `live` still reaches (left committed, never expected).
    fn trim(
        &mut self,
        budget: usize,
        live: &BTreeMap<usize, LiveRange>,
    ) -> (Vec<(usize, usize)>, usize) {
        let (mut out, mut under_live) = (Vec::new(), 0);
        while self.bytes > budget {
            let Some((s, e)) = self.oldest() else { break };
            let reaches = |(&a, r): (&usize, &LiveRange)| {
                page_up(a.saturating_add(r.len)).unwrap_or(usize::MAX) > s
            };
            if live.range(..e).next_back().is_some_and(reaches) {
                under_live += 1;
                continue;
            }
            self.mark(s, e, false);
            out.push((s, e));
        }
        (out, under_live)
    }
}

/// A free's pages `[from, to)` kept; past the budget the oldest kept are
/// decommitted. `live` is the live allocations (their lock held).
fn keep_range(
    k: &mut Kept,
    live: &BTreeMap<usize, LiveRange>,
    from: usize,
    to: usize,
    budget: usize,
) {
    k.keep(from, to);
    trim_to(k, live, budget);
}

/// Decommits the oldest kept ranges past `budget`. `live` as [`keep_range`]'s.
fn trim_to(k: &mut Kept, live: &BTreeMap<usize, LiveRange>, budget: usize) {
    let (gone, under_live) = k.trim(budget, live);
    if under_live != 0 {
        tracing::warn!(
            under_live,
            "write-combined heap: a kept range under a live allocation; left committed"
        );
    }
    for (s, e) in gone {
        decommit(s, e);
    }
}

/// The fault path only commits an already reserved page. It does not update
/// the allocator's eager-commit credits or the LRU's known-committed bits.
fn commit_fault_page(page: usize, protect: u32) -> bool {
    // SAFETY: callers supply a page of an owned reservation. An overlapping
    // decommit can make this instruction fault again, as it can with no lock.
    !unsafe { VirtualAlloc(page as *const _, PAGE, MEM_COMMIT, protect) }.is_null()
}

/// Installs the handler for an access of the heap outside a live
/// allocation, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        if what > 1 || !in_range(at) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // A read of the online engine's down a pointer that may be dead: it is answered « nothing there », and takes no page.
        if what == 0 && leonida_core::watched::answers_for_itself(r.ExceptionAddress as usize) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let page = at & !(PAGE - 1);
        // No lock is taken: a free giving the same page back at this moment
        // leaves it to fault once more.
        if !commit_fault_page(page, PROTECT.load(Relaxed) as u32) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // The first few are said unless the commit is made off the lock, where
        // first touches are expected while the lock is not held.
        if COUNTS[2].fetch_add(1, Relaxed) < 8 && !crate::perf_flags::wc_demand_fast() {
            tracing::warn!(
                at = format_args!("{at:#x}"),
                code = format_args!("{:#x}", r.ExceptionAddress as usize),
                write = what == 1,
                "write-combined heap: an access outside a live allocation, its page committed"
            );
        }
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits
    // memory of ours.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(outside));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_commit_then_first_touch_preserves_shared_page_until_a_frees() {
        let mut live = BTreeMap::new();
        let committed = AtomicU64::new(0);
        let peak = AtomicU64::new(0);
        let mut pages = BTreeMap::new();

        let a = 0x10000;
        let b = 0x10100;
        assert!(!commit_and_track(
            &mut live,
            &committed,
            &peak,
            a,
            64,
            |_, _| false
        ));
        assert_eq!(live.get(&a).unwrap().eager_commit_credit, 0);
        assert_eq!(committed.load(Relaxed), 0);

        assert!(commit_and_track(
            &mut live,
            &committed,
            &peak,
            b,
            64,
            |from, bytes| {
                pages.insert(from, vec![0; bytes]);
                true
            }
        ));
        assert_eq!(committed.load(Relaxed), PAGE as u64);
        assert_eq!(peak.load(Relaxed), PAGE as u64);

        // Lock-free first-touch handler (`outside`) commits page 0x10000
        // without touching `live` or `committed`, and A writes to it.
        pages.entry(0x10000).or_insert_with(|| vec![0; PAGE]);
        let marker = [0x5a; 8];
        pages.get_mut(&0x10000).unwrap()[..marker.len()].copy_from_slice(&marker);

        let decommit_b = untrack_and_decommit_range(&mut live, &committed, b).unwrap();
        assert!(decommit_b.0 >= decommit_b.1);
        assert_eq!(committed.load(Relaxed), 0);
        assert_eq!(&pages[&0x10000][..marker.len()], marker);
        assert!(live.contains_key(&a));

        let (from_a, to_a) = untrack_and_decommit_range(&mut live, &committed, a).unwrap();
        assert_eq!((from_a, to_a), (0x10000, 0x11000));
        for page in (from_a..to_a).step_by(PAGE) {
            pages.remove(&page);
        }
        assert!(pages.is_empty());
        assert_eq!(committed.load(Relaxed), 0);
    }

    #[test]
    fn failed_commit_alone_and_duplicate_address_keep_committed_exact() {
        let mut live = BTreeMap::new();
        let committed = AtomicU64::new(0);
        let peak = AtomicU64::new(0);

        assert!(!commit_and_track(
            &mut live,
            &committed,
            &peak,
            0x20000,
            64,
            |_, _| false
        ));
        assert_eq!(committed.load(Relaxed), 0);
        assert_eq!(
            untrack_and_decommit_range(&mut live, &committed, 0x20000),
            Some((0x20000, 0x21000))
        );
        assert_eq!(committed.load(Relaxed), 0);

        assert!(commit_and_track(
            &mut live,
            &committed,
            &peak,
            0x30000,
            64,
            |_, _| true
        ));
        assert_eq!(committed.load(Relaxed), PAGE as u64);

        // Re-allocating the same address without a free drops the previous credit.
        assert!(!commit_and_track(
            &mut live,
            &committed,
            &peak,
            0x30000,
            64,
            |_, _| false
        ));
        assert_eq!(committed.load(Relaxed), 0);
        assert_eq!(
            untrack_and_decommit_range(&mut live, &committed, 0x30000),
            Some((0x30000, 0x31000))
        );
        assert_eq!(committed.load(Relaxed), 0);
    }

    #[test]
    fn successful_overlapping_ranges_credit_shared_page_until_both_are_freed() {
        for free_first in [0x10000, 0x10100] {
            let mut live = BTreeMap::new();
            let committed = AtomicU64::new(0);
            let peak = AtomicU64::new(0);
            let a = 0x10000;
            let b = 0x10100;

            assert!(commit_and_track(
                &mut live,
                &committed,
                &peak,
                a,
                64,
                |_, _| true
            ));
            assert!(commit_and_track(
                &mut live,
                &committed,
                &peak,
                b,
                64,
                |_, _| true
            ));
            assert_eq!(committed.load(Relaxed), (2 * PAGE) as u64);
            assert_eq!(peak.load(Relaxed), (2 * PAGE) as u64);

            let free_second = if free_first == a { b } else { a };
            let first_span = untrack_and_decommit_range(&mut live, &committed, free_first).unwrap();
            assert!(first_span.0 >= first_span.1);
            assert_eq!(committed.load(Relaxed), PAGE as u64);

            let last_span = untrack_and_decommit_range(&mut live, &committed, free_second).unwrap();
            assert_eq!(last_span, (0x10000, 0x11000));
            assert_eq!(committed.load(Relaxed), 0);
        }
    }

    #[test]
    fn overflowing_page_spans_are_rejected_before_tracking_or_committing() {
        let mut live = BTreeMap::new();
        let committed = AtomicU64::new(0);
        let peak = AtomicU64::new(0);

        for (at, len) in [(usize::MAX - 7, 16), (usize::MAX - PAGE + 1, 1)] {
            assert!(!commit_and_track(
                &mut live,
                &committed,
                &peak,
                at,
                len,
                |_, _| panic!("an overflowing span must not be committed")
            ));
        }

        assert!(live.is_empty());
        assert_eq!(committed.load(Relaxed), 0);
        assert_eq!(peak.load(Relaxed), 0);
    }
}

#[cfg(test)]
mod keep_tests {
    use super::*;

    #[test]
    fn keep_budget_is_64_mib_unless_said_otherwise() {
        for (raw, mib) in [
            (None, 64),
            (Some(""), 64),
            (Some(" "), 64),
            (Some("0"), 0),
            (Some("OFF"), 0),
            (Some("false"), 0),
            (Some("no"), 0),
            (Some("invalid"), 0),
            (Some("-16"), 0),
            (Some("1"), 64),
            (Some(" On "), 64),
            (Some("true"), 64),
            (Some("yes"), 64),
            (Some("2"), 2),
            (Some(" 16 "), 16),
            (Some("32"), 32),
            (Some("512"), 256),
            (Some("18446744073709551615"), 256),
        ] {
            assert_eq!(parse_keep_budget(raw), mib << 20, "{raw:?}");
        }
    }

    fn reserved() -> Kept {
        let mut k = Kept::new();
        k.reserve(0x10000, 0x10000 + 64 * PAGE);
        k
    }

    #[test]
    fn kept_ranges_split_and_age() {
        let mut k = Kept::new();
        k.keep(0x1000, 0x5000);
        k.keep(0x8000, 0x9000);
        assert_eq!(k.bytes, 0x5000);
        k.take(0x2000, 0x3000);
        assert_eq!(k.bytes, 0x4000);
        assert_eq!(k.oldest(), Some((0x1000, 0x2000)));
        assert_eq!(k.oldest(), Some((0x3000, 0x5000)));
        assert_eq!(k.oldest(), Some((0x8000, 0x9000)));
        assert_eq!((k.oldest(), k.bytes), (None, 0));
        k.keep(0x1000, 0x3000);
        k.keep(0x2000, 0x4000);
        assert_eq!(k.bytes, 0x3000);
        assert_eq!(k.oldest(), Some((0x1000, 0x2000)));
    }

    #[test]
    fn committed_pages_serve_an_allocation_again() {
        let mut k = reserved();
        let (a, b) = (0x10000 + 4 * PAGE, 0x10000 + 8 * PAGE);
        assert!(!k.all(a, b));
        k.mark(a, b, true);
        k.keep(a, b);
        k.take(a, b);
        assert_eq!(k.bytes, 0);
        assert!(k.all(a, b));
        assert!(!k.all(a, b + PAGE));
        assert!(!k.all(0x1000, 0x3000));
    }

    #[test]
    fn past_the_budget_the_oldest_are_let_go() {
        let mut k = reserved();
        let page = |n: usize| 0x10000 + n * PAGE;
        for n in [0, 2, 4] {
            k.mark(page(n), page(n + 2), true);
            k.keep(page(n), page(n + 2));
        }
        let none = BTreeMap::new();
        assert_eq!(k.trim(6 * PAGE, &none), (vec![], 0));
        assert_eq!(k.trim(4 * PAGE, &none), (vec![(page(0), page(2))], 0));
        assert_eq!(k.bytes, 4 * PAGE);
        assert!(!k.all(page(0), page(2)));
        assert!(k.all(page(2), page(6)));
        let live = BTreeMap::from([(
            page(3),
            LiveRange {
                len: 16,
                eager_commit_credit: 0,
                generation: 0,
            },
        )]);
        assert_eq!(k.trim(0, &live), (vec![(page(4), page(6))], 1));
        assert_eq!(k.bytes, 0);
        assert!(k.all(page(2), page(4)));
    }

    /// While the PC is short of memory the kept pages go a step at a time, the
    /// oldest first, and really go; those a live allocation reaches stay.
    #[test]
    fn kept_pages_go_back_a_step_at_a_time() {
        use windows_sys::Win32::System::Memory::{
            MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery,
        };
        const HALF: usize = RELIEF_STEP / 2;
        // SAFETY: a reservation of this test's own, released at its end.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 4 * HALF, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let mut k = Kept::new();
        k.reserve(base, base + 4 * HALF);
        let at = |n: usize| base + n * HALF;
        for n in [2, 0, 1, 3] {
            k.mark(at(n), at(n + 1), true);
            k.keep(at(n), at(n + 1));
        }
        let committed = |n: usize| {
            // SAFETY: plain data the query fills in, of the test's own pages.
            let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: an out pointer of the right size.
            unsafe { VirtualQuery(at(n) as *const _, &mut m, size_of_val(&m)) };
            m.State == MEM_COMMIT
        };
        let live = BTreeMap::from([(at(1), LiveRange { len: 16, eager_commit_credit: 0, generation: 0 })]);
        step_down(&mut k, &live);
        assert_eq!((0..4).map(committed).collect::<Vec<_>>(), [false, true, false, true]);
        assert_eq!(k.bytes, 2 * HALF);
        assert!(!k.all(at(0), at(1)) && k.all(at(3), at(4)), "what went is not taken for committed");
        step_down(&mut k, &live);
        assert_eq!((0..4).map(committed).collect::<Vec<_>>(), [false, true, false, false], "a live one stays");
        assert_eq!(k.bytes, 0);
        // SAFETY: the reservation made above.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn stale_commit_cannot_credit_an_address_reused_after_a_failed_commit() {
        let counters = [const { AtomicU64::new(0) }; 8];
        let state = Mutex::new(Live {
            ranges: BTreeMap::new(),
            next: 0,
            kept: reserved(),
        });
        let at = 0x12000;
        let old = state.lock().unwrap().add(at, 64, &counters);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                barrier.wait();
                let mut state = state.lock().unwrap();
                assert!(!state.credit(at, old, PAGE as u64, &counters));
            });
            let mut state = state.lock().unwrap();
            let reused = state.add(at, 64, &counters);
            assert!(state.credit(at, reused, PAGE as u64, &counters));
            drop(state);
            barrier.wait();
        });
        assert_eq!(counters[0].load(Relaxed), PAGE as u64);
        assert_eq!(counters[1].load(Relaxed), PAGE as u64);
    }

    #[test]
    fn a_free_over_a_live_neighbour_keeps_only_the_pages_it_does_not_share() {
        let counters = [const { AtomicU64::new(0) }; 8];
        let mut live = Live {
            ranges: BTreeMap::new(),
            next: 0,
            kept: reserved(),
        };
        let (a, b) = (0x10000 + 2 * PAGE, 0x10000 + 2 * PAGE + 0x100);
        for at in [a, b] {
            let generation = live.add(at, 64, &counters);
            assert!(live.credit(at, generation, PAGE as u64, &counters));
        }
        let (from, to) = untrack_and_decommit_range(&mut live.ranges, &counters[0], b).unwrap();
        assert!(
            from >= to,
            "a page the live neighbour reaches is not given up"
        );
        let (from, to) = untrack_and_decommit_range(&mut live.ranges, &counters[0], a).unwrap();
        live.kept.mark(from, to, true);
        keep_range(&mut live.kept, &live.ranges, from, to, 4 * PAGE);
        assert_eq!(live.kept.bytes, PAGE);
        assert!(live.kept.all(from, to));
        assert_eq!(counters[0].load(Relaxed), 0);
    }

    #[test]
    fn concurrent_first_touches_commit_reserved_pages_without_live_metadata() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE};
        const PAGES: usize = 64;
        // SAFETY: the test owns this reservation until all threads join.
        let base =
            unsafe { VirtualAlloc(std::ptr::null(), PAGES * PAGE, MEM_RESERVE, PAGE_READWRITE) }
                as usize;
        assert_ne!(base, 0);
        struct Reservation(usize);
        impl Drop for Reservation {
            fn drop(&mut self) {
                // SAFETY: the reservation belongs to this test.
                unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
            }
        }
        let _reservation = Reservation(base);
        std::thread::scope(|scope| {
            for worker in 0..8 {
                scope.spawn(move || {
                    for page in (0..PAGES).cycle().take(PAGES * 4) {
                        let address = base + page * PAGE;
                        assert!(commit_fault_page(address, PAGE_READWRITE));
                        // SAFETY: the page was committed and each worker owns
                        // a distinct byte, even when the commits overlap.
                        unsafe { ((address + worker) as *mut u8).write((worker + 1) as u8) };
                    }
                });
            }
        });
        for page in 0..PAGES {
            // SAFETY: each byte was initialized before the threads joined.
            let bytes = unsafe { std::slice::from_raw_parts((base + page * PAGE) as *const u8, 8) };
            assert_eq!(bytes, &[1, 2, 3, 4, 5, 6, 7, 8]);
        }
    }
}
