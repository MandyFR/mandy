//! The PC's memory: one thread that looks at it once a second and, while the PC
//! is short of it, gives back what the layer keeps only to be faster, in one
//! order (`LEONIDA_RAM_RELIEF`, on by default; `0`: none of this, and each part
//! as its own switch says).
//!
//! On a PC with 16 GB of RAM or less the title, the layer and the driver fill
//! it. Windows then moves pages the title uses to the page file, and the
//! picture stands while they come back; with no commit left, allocations fail
//! and the title ends. What nothing uses at that moment goes first, what costs
//! least to have again before the rest:
//!
//! | Free RAM or commit | What goes |
//! | --- | --- |
//! | under 6 GiB of RAM | with `LEONIDA_TRIM_EMPTY_PAGES`, until 8 GiB are free: pages of the title's heaps that hold only zeros leave the working set (`crate::emptypages`) |
//! | under 2 GiB | the driver's shader cache leaves the working set (`crate::drivercache`: clean pages of files, read again from the standby list or the disk), at most once a minute; no heap is made ahead of need; the streamed pool's budget does not grow (`crate::pager`) |
//! | still, [`HEAD_START`] s later | freed pages of the title's write-combined heap (`crate::wcdemand`), the streaming allocator's kept for its next hand-outs (`crate::pager`), mip read buffers and decoded storage requests nobody took for seconds, the empty read-back and shared heaps of 128 MiB (`crate::heaps`) |
//! | under 1 GiB | the empty upload heap too |
//!
//! It ends only with 3 GiB free again, of both. Commit counts as RAM does, but
//! the driver's cache is no help for it (a file's pages take none): with commit
//! short, or either under 1 GiB, nothing waits for it. Only memory in no use is
//! given back, and none of it is taken again meanwhile, so nothing drawn
//! changes: later reads and buffers ask the system for memory again.
//!
//! **No frame waits for it.** The thread is this module's own: it makes the
//! system calls that free memory (a heap's destruction can take tens of
//! milliseconds), where the frame's and the lists' threads made them. While the
//! PC is short, a heap a list's thread empties beside its pool's spare is left
//! in the pool, for the next buffers or for this thread, which is woken for it.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md): the order, its lines
//! and the head start are theirs; the thread, and what it gives back, ours.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GIB: u64 = 1 << 30;
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// The seconds the driver's cache has to bring the RAM back before anything the
/// layer would have to make again goes.
const HEAD_START: u32 = 2;
/// Commit under this is short whatever the RAM (`crate::heaps::RAM_BACK`, where
/// a shortage ends).
const COMMIT_SHORT: u64 = 3 * GIB;
/// Under this nothing waits, until [`CRITICAL_OVER`].
const CRITICAL: u64 = GIB;
const CRITICAL_OVER: u64 = 3 * GIB / 2;
/// The least time between two lines where the level changed, for a PC that
/// hovers at one, and where only something was given back.
const LINE_MS: u64 = 10_000;
const GIVEN_MS: u64 = 60_000;

/// What Windows says of the memory, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Memory {
    total: u64,
    free: u64,
    commit_limit: u64,
    commit_free: u64,
}

fn memory() -> Option<Memory> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a sized structure the call fills in.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(Memory {
        total: m.ullTotalPhys,
        free: m.ullAvailPhys,
        commit_limit: m.ullTotalPageFile,
        commit_free: m.ullAvailPageFile + crate::page_file::held(),
    })
}

/// The PC's physical memory, in bytes (none: not known).
pub(crate) fn installed() -> Option<u64> {
    memory().map(|m| m.total).filter(|&total| total != 0)
}

/// Windows' commit still free, in bytes: with none left, allocations fail.
pub(crate) fn commit_free() -> Option<u64> {
    memory().map(|m| m.commit_free)
}

/// The process's working set and commit, in bytes (0: not known).
fn process() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut p = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure the call fills in.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb) };
    (p.WorkingSetSize as u64, crate::page_file::used(p.PagefileUsage as u64))
}

/// Where memory given back came from. (The driver's cache has no count: which of
/// its pages were in RAM is not asked, its own line says the working set.)
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Source {
    /// The title's write-combined heap (`crate::wcdemand`).
    FreedPages = 0,
    /// Mip read buffers (`crate::mips`).
    ReadBuffers = 1,
    /// Empty heaps (`crate::heaps`).
    Heaps = 2,
    /// Streamed memory's pages kept for the next hand-outs (`crate::pager`).
    KeptPages = 3,
    /// Empty pages of the title's heaps, out of RAM (`crate::emptypages`).
    EmptyPages = 4,
}

static GIVEN: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Counts `bytes` that went only because the PC is short of memory.
pub(crate) fn gave(source: Source, bytes: u64) {
    GIVEN[source as usize].fetch_add(bytes, Relaxed);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Level {
    #[default]
    Enough,
    Short,
    Critical,
}

/// The level at `left` (commit and RAM free; none: the query failed, the level
/// stays), `short` being the answer of `crate::heaps::ram_short`.
fn level(before: Level, short: bool, left: Option<(u64, u64)>) -> Level {
    if !short {
        return Level::Enough;
    }
    let Some((commit, physical)) = left else {
        return if before == Level::Enough { Level::Short } else { before };
    };
    let line = if before == Level::Critical { CRITICAL_OVER } else { CRITICAL };
    if commit.min(physical) < line { Level::Critical } else { Level::Short }
}

#[derive(Default)]
struct Relief {
    level: Level,
    /// Looks in a row that found the PC short.
    seconds: u32,
    /// The driver's cache was asked for when this shortage began.
    cache_first: bool,
}

impl Relief {
    /// Whether the layer's own reserves go at this look. `ask_cache` asks for the
    /// driver's cache and says whether that starts now.
    fn step(&mut self, short: bool, left: Option<(u64, u64)>, ask_cache: impl FnOnce() -> bool) -> bool {
        self.level = level(self.level, short, left);
        if !short {
            (self.seconds, self.cache_first) = (0, false);
            return false;
        }
        let asked = ask_cache();
        if self.seconds == 0 {
            self.cache_first = asked;
        }
        self.seconds = self.seconds.saturating_add(1);
        let commit_short = left.is_none_or(|(commit, _)| commit < COMMIT_SHORT);
        commit_short || self.level == Level::Critical || !self.cache_first || self.seconds > HEAD_START
    }
}

/// The level last said, and when.
#[derive(Default)]
struct Said {
    level: Level,
    at: Option<u64>,
}

impl Said {
    /// Whether a line is due at `now` (ms): the level changed, or it stays and
    /// something was `given` back since the last one.
    fn due(&mut self, level: Level, given: bool, now: u64) -> bool {
        let wait = match (level != self.level, given) {
            (true, _) => LINE_MS,
            (false, true) => GIVEN_MS,
            (false, false) => return false,
        };
        if self.at.is_some_and(|at| now.saturating_sub(at) < wait) {
            return false;
        }
        (self.level, self.at) = (level, Some(now));
        true
    }
}

/// The thread, once it runs.
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();
/// The PC is short of memory, by the last look (never without the thread).
static SHORT: AtomicBool = AtomicBool::new(false);

/// Windows has commit left beyond what is short, by the last look (never without the thread).
static COMMIT_LEFT: AtomicBool = AtomicBool::new(false);

/// The layer gives back its own reserves, by the last look.
static GIVING: AtomicBool = AtomicBool::new(false);

/// Whether the layer gives back its own reserves now, so refills none of them
/// (false without the thread).
pub(crate) fn giving() -> bool {
    GIVING.load(Relaxed)
}

/// `LEONIDA_RAM_RELIEF`, read once.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_RAM_RELIEF"))
}

/// Starts the thread, at the first call: whether it runs.
pub(crate) fn start() -> bool {
    static RUNS: OnceLock<bool> = OnceLock::new();
    *RUNS.get_or_init(|| {
        if !on() {
            tracing::info!("PC memory: nothing is given back in one order (LEONIDA_RAM_RELIEF=0)");
            return false;
        }
        match std::thread::Builder::new().name("leonida-ram".into()).spawn(run) {
            Ok(handle) => THREAD.set(handle.thread().clone()).is_ok(),
            Err(error) => {
                tracing::warn!(%error, "PC memory: its thread could not start");
                false
            }
        }
    })
}

/// Whether the thread decides what goes.
pub(crate) fn running() -> bool {
    THREAD.get().is_some()
}

/// Whether the PC is short of memory (by the last look; false without the
/// thread).
pub(crate) fn short() -> bool {
    SHORT.load(Relaxed)
}

/// Whether allocations are sure to work though the PC is [`short`]: it is the RAM alone, and
/// Windows can put pages of others in the page file (by the last look; false without the thread).
pub(crate) fn commit_left() -> bool {
    COMMIT_LEFT.load(Relaxed)
}

/// The thread has a heap to release (`crate::heaps::extras`).
pub(crate) fn wake() {
    if let Some(thread) = THREAD.get() {
        thread.unpark();
    }
}

static REPORTS: Mutex<Vec<fn(bool)>> = Mutex::new(Vec::new());

/// `report` is told at each look whether the layer gives back what it keeps, on
/// this module's thread (`leonida_hle`'s decoded storage requests).
pub fn on_ram_relief(report: fn(bool)) {
    REPORTS.lock().unwrap_or_else(|e| e.into_inner()).push(report);
}

fn run() {
    // (Not below the title's threads: it takes the pools' lock (`crate::heaps`) and
    // those of the memory it gives back, which they wait for. A look a second.)
    let (mut relief, mut said) = (Relief::default(), Said::default());
    line("at the start");
    let mut next = Instant::now();
    loop {
        if Instant::now() >= next {
            next = Instant::now() + LOOK_EVERY;
            look(&mut relief, &mut said);
        }
        crate::heaps::extras();
        std::thread::park_timeout(next.saturating_duration_since(Instant::now()));
    }
}

fn look(relief: &mut Relief, said: &mut Said) {
    let left = memory().map(|m| (m.commit_free, m.free));
    crate::emptypages::second(left);
    let short = crate::heaps::ram_short(SHORT.load(Relaxed), left);
    SHORT.store(short, Relaxed);
    COMMIT_LEFT.store(left.is_some_and(|(commit, _)| commit >= COMMIT_SHORT), Relaxed);
    let give = relief.step(short, left, || crate::drivercache::on_low_ram(left.map(|(_, physical)| physical)));
    let reports = REPORTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for report in reports {
        report(give);
    }
    GIVING.store(give, Relaxed);
    if give {
        crate::pager::reclaim_kept();
    }
    crate::wcdemand::relieve(give);
    crate::mips::trim_read_pool(give);
    crate::heaps::look(short, crate::heaps::Relief::of(give, relief.level == Level::Critical));
    let before = said.level;
    let given = GIVEN.iter().any(|n| n.load(Relaxed) != 0);
    if said.due(relief.level, given, crate::host::now_ms()) {
        let now = relief.level;
        line(&if before == now { format!("still {now:?}") } else { format!("{before:?} to {now:?}") });
    }
}

/// The INFO line: what Windows has left, what the process and the layer hold of
/// it, and what went for want of it since the last one.
fn line(when: &str) {
    use crate::hostmem::Place;
    let mb = |b: u64| b >> 20;
    let m = memory().unwrap_or_default();
    let (working_set, commit) = process();
    let account = crate::hostmem::now();
    let [pages, reads, heaps, kept, empty] = GIVEN.each_ref().map(|n| mb(n.swap(0, Relaxed)));
    tracing::info!(
        level = when,
        ram_mb = mb(m.total),
        ram_free_mb = mb(m.free),
        commit_limit_mb = mb(m.commit_limit),
        commit_free_mb = mb(m.commit_free),
        process_ram_mb = mb(working_set),
        process_commit_mb = mb(commit),
        buffers_mb = mb(account.total(Place::Pc)),
        of_them_free_mb = mb(account.free[Place::Pc as usize]),
        read_buffers_kept_mb = mb(crate::mips::read_pool_bytes()),
        streamed_pages_kept_mb = ?crate::pager::kept_bytes().map(mb),
        driver_cache_mapped_mb = ?crate::drivercache::mapped_mb(),
        let_go_pages_mb = pages,
        let_go_reads_mb = reads,
        let_go_heaps_mb = heaps,
        let_go_streamed_pages_mb = kept,
        let_go_empty_pages_mb = empty,
        "PC memory (LEONIDA_RAM_RELIEF)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn both(n: u64) -> Option<(u64, u64)> {
        Some((n, n))
    }

    /// RAM alone short, the page file large.
    const fn ram_only(physical: u64) -> Option<(u64, u64)> {
        Some((40 * GIB, physical))
    }

    #[test]
    fn the_driver_cache_goes_first_and_the_rest_only_if_the_ram_stays_short() {
        let mut relief = Relief::default();
        assert!(!relief.step(false, both(8 * GIB), || panic!("not short")));
        for _ in 0..HEAD_START {
            assert!(!relief.step(true, ram_only(3 * GIB / 2), || true));
        }
        // A second pass is refused for a minute: no new head start.
        assert!(relief.step(true, ram_only(3 * GIB / 2), || false));
        assert!(!relief.step(false, both(4 * GIB), || panic!("not short")));
        assert!(!relief.step(true, ram_only(3 * GIB / 2), || true), "a new shortage, a new head start");
    }

    #[test]
    fn nothing_waits_without_a_driver_cache_or_where_it_cannot_help() {
        assert!(Relief::default().step(true, ram_only(3 * GIB / 2), || false));
        assert!(Relief::default().step(true, ram_only(CRITICAL - 1), || true));
        for commit in [CRITICAL - 1, 2 * GIB - 1, COMMIT_SHORT - 1] {
            assert!(Relief::default().step(true, Some((commit, 8 * GIB)), || true), "{commit}");
        }
        assert!(Relief::default().step(true, None, || true), "not known to be free");
        // Commit can run short during the head start too.
        let mut relief = Relief::default();
        assert!(!relief.step(true, Some((COMMIT_SHORT, 3 * GIB / 2)), || true));
        assert!(relief.step(true, Some((COMMIT_SHORT - 1, 3 * GIB / 2)), || false));
    }

    #[test]
    fn the_level_does_not_flicker_at_the_critical_line() {
        assert_eq!(level(Level::Enough, true, both(CRITICAL)), Level::Short);
        assert_eq!(level(Level::Short, true, both(CRITICAL - 1)), Level::Critical);
        assert_eq!(level(Level::Critical, true, both(CRITICAL_OVER - 1)), Level::Critical);
        assert_eq!(level(Level::Critical, true, both(CRITICAL_OVER)), Level::Short);
        assert_eq!(level(Level::Critical, true, None), Level::Critical);
        assert_eq!(level(Level::Enough, true, None), Level::Short);
        assert_eq!(level(Level::Critical, false, both(0)), Level::Enough);
    }

    #[test]
    fn a_change_is_said_once_and_a_hovering_level_not_at_every_look() {
        let mut said = Said::default();
        assert!(!said.due(Level::Enough, false, 0));
        assert!(said.due(Level::Short, false, 1_000));
        assert!(!said.due(Level::Short, false, 600_000));
        assert!(said.due(Level::Critical, true, 601_000));
        assert!(!said.due(Level::Short, true, 602_000));
        assert!(!said.due(Level::Critical, false, 611_000), "back at the level last said");
        assert!(said.due(Level::Enough, false, 611_000));
        // What goes while the level stays is said once a minute.
        assert!(!said.due(Level::Enough, true, 670_999));
        assert!(said.due(Level::Enough, true, 671_000));
    }

    #[test]
    fn the_figures_are_windows_own() {
        let m = memory().expect("GlobalMemoryStatusEx answers");
        assert!(m.free <= m.total && m.commit_free <= m.commit_limit && m.total > 0);
        let (working_set, commit) = process();
        assert!(working_set > 0 && commit > 0);
    }
}
