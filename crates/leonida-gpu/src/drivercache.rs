//! The NVIDIA driver's own shader cache (DXCache) out of the working set
//! (`LEONIDA_DRIVER_CACHE_TRIM`, off by default).
//!
//! The driver maps its cache files (`...\NVIDIA\DXCache\*.nvph`) into the
//! process and reads the pipelines it makes from them. The pages it read stay
//! in the process's working set: file pages, the same on disk, that count
//! in the RAM the process holds while nothing reads them again. Taking them
//! out of the working set (`VirtualUnlock` on memory that is not locked does
//! that) puts them on the system's standby list: the RAM is the system's to
//! give, and a page read again comes back from there (or from the file). The
//! files on disk are not touched, nor what the driver keeps of its own.
//!
//! With the switch on, a thread of the lowest priority looks for the views of
//! the cache ([`find`]: every allocation of the process, one query each where
//! the system answers for a whole allocation) and takes each new one out of
//! the working set, 16 MB at a time, each piece checked to still be that view
//! and to have no page locked in the working set first ([`take_out`]):
//!
//! - at [`LOOKS`] looks a minute apart from the first second of the frame
//!   meter (the views the driver maps as the world loads);
//! - after a burst of pipelines made without a blob of ours (the driver
//!   compiles them and may map more of its cache), [`SETTLE`] after its first
//!   one, and no sooner than [`COOLDOWN`] after the last look.
//!
//! A view taken out once is not taken out again (its pages read since stay:
//! a second pass over gigabytes of views would hold the working set's lock
//! while the title's threads fault pages in). `LEONIDA_DRIVER_CACHE_TRIM=report`
//! looks and says, and takes nothing out. One INFO line a look that found a
//! new view, with the working set before and after it. Not on Wine.
//!
//! Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

/// The least size of a view of the cache (its files are larger).
const VIEW_LEAST: usize = 4 << 20;
/// What one `VirtualUnlock` takes out, and the pause between two: small,
/// so the working set's lock is held briefly each time (the title's
/// threads take it on every page fault).
const PIECE: usize = 16 << 20;
/// A page of the system's (the working set's unit).
const PAGE: usize = 4096;
const PIECE_PAUSE: Duration = Duration::from_millis(2);
/// The scheduled looks and the time between them.
const LOOKS: u32 = 5;
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// After the first pipeline of a burst, the wait before the look (the burst
/// goes on meanwhile), and the least time between two looks.
const SETTLE: Duration = Duration::from_secs(2);
const COOLDOWN: Duration = Duration::from_secs(5);

/// What the switch asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    /// Take the views out of the working set.
    Trim,
    /// Look and say only.
    Report,
}

fn parse_mode(word: Option<&str>) -> Mode {
    match word.map(str::to_ascii_lowercase).as_deref() {
        Some("1" | "on" | "true" | "yes") => Mode::Trim,
        Some("report") => Mode::Report,
        _ => Mode::Off,
    }
}

/// `LEONIDA_DRIVER_CACHE_TRIM`: `1` (take out), `report`, or off (unset,
/// `0`); read once.
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        parse_mode(leonida_core::switch::word(
            "LEONIDA_DRIVER_CACHE_TRIM",
            &["0", "off", "false", "no", "1", "on", "true", "yes", "report"],
        ))
    })
}

/// The worker, once started; a pipeline made without a blob wakes it.
static WORKER: OnceLock<std::thread::Thread> = OnceLock::new();
/// A pipeline was made without a blob since the last look.
static PENDING: AtomicBool = AtomicBool::new(false);
/// Since the start: views taken out, their MB, pieces skipped (the range
/// was no longer the view: must stay 0).
static TOTAL: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Starts the worker where the switch asks for it (once; from
/// `crate::hostmem::second`).
pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let mode = mode();
        if mode == Mode::Off || crate::host::on_wine() {
            return;
        }
        match std::thread::Builder::new().name("leonida-driver-cache".into()).spawn(move || run(mode)) {
            Ok(handle) => {
                let _ = WORKER.set(handle.thread().clone());
                tracing::info!(
                    ?mode,
                    "driver shader cache: its views are taken out of the working set once each, at {LOOKS} looks a \
                     minute apart and after bursts of pipelines made without a blob; the files stay as they are \
                     (LEONIDA_DRIVER_CACHE_TRIM)"
                );
            }
            Err(error) => tracing::warn!(%error, "driver shader cache: its worker could not start"),
        }
    });
}

/// A pipeline made without a blob of ours (`crate::pipeline::blobs`): the
/// driver compiled it and may have mapped more of its cache. Wakes the
/// worker once a burst.
pub(crate) fn uncached_pipeline_made() {
    if let Some(worker) = WORKER.get()
        && !PENDING.swap(true, Relaxed)
    {
        worker.unpark();
    }
}

/// When the look for a burst first seen at `burst` is due, the last look
/// having been at `last`.
fn burst_due(burst: Instant, last: Option<Instant>) -> Instant {
    let settled = burst + SETTLE;
    last.map_or(settled, |last| settled.max(last + COOLDOWN))
}

/// A view of the cache: where, how long, and its file as the system names it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct View {
    base: usize,
    len: usize,
    path: String,
}

/// Whether a mapped file is the driver's shader cache, by its path as the
/// system gives it (`\Device\HarddiskVolumeN\...\NVIDIA\DXCache\x.nvph`).
fn is_driver_cache(path: &str) -> bool {
    path.to_ascii_lowercase().contains("\\nvidia\\dxcache\\")
}

fn run(mode: Mode) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
    // SAFETY: this thread's own priority. Lowest, not idle: a thread of idle
    // priority holding the working set's lock (in `VirtualUnlock`) could be
    // kept off the processor by busy threads while the title's threads wait
    // for that lock to fault pages in.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    let mut done: Vec<View> = Vec::new();
    let mut looks = 0;
    let mut next_look = Instant::now() + LOOK_EVERY;
    let mut burst: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    loop {
        let now = Instant::now();
        if burst.is_none() && PENDING.load(Relaxed) {
            burst = Some(now);
        }
        if looks < LOOKS && now >= next_look {
            looks += 1;
            next_look = now + LOOK_EVERY;
            look(mode, &mut done, Some(looks));
            last = Some(Instant::now());
            continue;
        }
        if let Some(b) = burst {
            let due = burst_due(b, last);
            if now >= due {
                PENDING.store(false, Relaxed);
                burst = None;
                look(mode, &mut done, None);
                last = Some(Instant::now());
                continue;
            }
        }
        let wake = [burst.map(|b| burst_due(b, last)), (looks < LOOKS).then_some(next_look)].into_iter().flatten().min();
        match wake {
            Some(at) => std::thread::park_timeout(at.saturating_duration_since(now)),
            None => std::thread::park(),
        }
    }
}

/// One look: the views found, the new ones taken out (or only said, in
/// report), and its line where a view was new or the look was scheduled.
fn look(mode: Mode, done: &mut Vec<View>, scheduled: Option<u32>) {
    let began = Instant::now();
    let views = find();
    done.retain(|v| views.contains(v));
    let fresh: Vec<View> = views.iter().filter(|v| !done.contains(v)).cloned().collect();
    let before = working_set();
    let (mut skipped, mut locked) = (0, 0);
    if mode == Mode::Trim {
        for view in &fresh {
            let (missed, held) = take_out(view);
            skipped += missed;
            locked += held;
            if missed == 0 {
                TOTAL[0].fetch_add(1, Relaxed);
                TOTAL[1].fetch_add((view.len >> 20) as u64, Relaxed);
                done.push(view.clone());
            }
        }
        TOTAL[2].fetch_add(skipped, Relaxed);
    }
    if fresh.is_empty() && scheduled.is_none() {
        return;
    }
    let after = working_set();
    let mb = |b: Option<u64>| b.map_or_else(|| "?".to_owned(), |b| (b >> 20).to_string());
    let mapped: u64 = views.iter().map(|v| v.len as u64).sum();
    let when = scheduled.map_or_else(|| "after pipelines made without a blob".to_owned(), |n| format!("look {n} of {LOOKS}"));
    tracing::info!(
        "driver shader cache (LEONIDA_DRIVER_CACHE_TRIM {mode:?}), {when}: {} views of {} MB mapped, {} new{}; pieces \
         skipped as the range was no longer that view {skipped} (must be 0), left in as some page was locked \
         {locked}; working set {} MB before, {} MB after; \
         since the start {} views ({} MB) taken out; {} ms",
        views.len(),
        mapped >> 20,
        fresh.len(),
        match mode {
            Mode::Trim if !fresh.is_empty() => " taken out of the working set",
            Mode::Report if !fresh.is_empty() => " (report: left in)",
            _ => "",
        },
        mb(before),
        mb(after),
        TOTAL[0].load(Relaxed),
        TOTAL[1].load(Relaxed),
        began.elapsed().as_millis(),
    );
}

/// The process's working set, in bytes.
fn working_set() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: plain data the call fills in.
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: our own process and a sized structure.
    (unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0).then_some(c.WorkingSetSize as u64)
}

fn query(at: usize) -> Option<windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION> {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: plain data the query fills in.
    let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: an out pointer of the right size; any address may be asked.
    (unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } != 0).then_some(m)
}

/// The end of the allocation at `base`, in one query
/// (`QueryVirtualMemoryInformation`, Windows 10 1803 and later, looked up
/// at run time); `None` where the system does not answer it.
fn allocation_end(base: usize) -> Option<usize> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows_sys::Win32::System::Memory::{MemoryRegionInfo, WIN32_MEMORY_REGION_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    type Query = unsafe extern "system" fn(*mut c_void, *const c_void, i32, *mut c_void, usize, *mut usize) -> i32;
    static QUERY: OnceLock<Option<Query>> = OnceLock::new();
    let query = (*QUERY.get_or_init(|| {
        // SAFETY: lookups in a system module the process has loaded; the
        // function's signature is `Query`'s.
        unsafe {
            let module = GetModuleHandleA(c"kernelbase.dll".as_ptr().cast());
            if module.is_null() {
                return None;
            }
            let f = GetProcAddress(module, c"QueryVirtualMemoryInformation".as_ptr().cast())?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(f))
        }
    }))?;
    let mut info = WIN32_MEMORY_REGION_INFORMATION::default();
    // SAFETY: our own address space; a sized structure the call fills in.
    let ok = unsafe {
        query(
            GetCurrentProcess(),
            base as *const c_void,
            MemoryRegionInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of_val(&info),
            std::ptr::null_mut(),
        )
    } != 0;
    let end = base.checked_add(info.RegionSize)?;
    (ok && info.AllocationBase as usize == base && end > base).then_some(end)
}

/// The end of the allocation at `alloc` from `from` on, region by region
/// (where [`allocation_end`] has no answer).
fn walk_allocation(alloc: usize, mut from: usize) -> usize {
    while let Some(m) = query(from) {
        if m.AllocationBase as usize != alloc || m.RegionSize == 0 {
            break;
        }
        let Some(next) = (m.BaseAddress as usize).checked_add(m.RegionSize) else { break };
        from = next;
    }
    from
}

/// The name of the file mapped at `at`, as the system gives it.
fn mapped_path(at: usize) -> Option<String> {
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut name = [0u16; 1024];
    // SAFETY: a mapping of our own process; at most `name.len()` words written.
    let n = unsafe { K32GetMappedFileNameW(GetCurrentProcess(), at as *const _, name.as_mut_ptr(), name.len() as u32) };
    (n > 0 && (n as usize) < name.len()).then(|| String::from_utf16_lossy(&name[..n as usize]))
}

/// The views of the driver's cache in the process: every allocation looked
/// at once, from its first address (a pause of 1 ms every 256).
fn find() -> Vec<View> {
    use windows_sys::Win32::System::Memory::MEM_MAPPED;
    let mut views = Vec::new();
    let mut at = 0usize;
    let mut steps = 0u32;
    while let Some(m) = query(at) {
        let base = m.BaseAddress as usize;
        let Some(next) = base.checked_add(m.RegionSize).filter(|&n| n > at) else { break };
        let alloc = m.AllocationBase as usize;
        let end = if alloc == 0 {
            next
        } else {
            allocation_end(alloc).filter(|&e| e > at).unwrap_or_else(|| walk_allocation(alloc, next))
        };
        if m.Type == MEM_MAPPED
            && alloc == at
            && end - at >= VIEW_LEAST
            && let Some(path) = mapped_path(at).filter(|p| is_driver_cache(p))
        {
            views.push(View { base: at, len: end - at, path });
        }
        at = end.max(next);
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(256) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    views
}

/// Whether a working set entry's attributes (`PSAPI_WORKING_SET_EX_BLOCK`)
/// say a page in the working set (`Valid`, bit 0) that is locked in it
/// (`Locked`, bit 22).
fn locked_page(attributes: usize) -> bool {
    attributes & 1 != 0 && attributes & (1 << 22) != 0
}

/// Whether a page of `[at, at + n)` is locked in the working set
/// (`QueryWorkingSetEx`); a failed query counts as locked (left in).
fn any_locked(at: usize, n: usize, entries: &mut Vec<[usize; 2]>) -> bool {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    entries.clear();
    entries.extend((0..n.div_ceil(PAGE)).map(|i| [at + i * PAGE, 0]));
    // SAFETY: our own process; `entries` holds that many entries of two
    // words (address, attributes), as `PSAPI_WORKING_SET_EX_INFORMATION` is
    // laid out.
    let ok = unsafe {
        K32QueryWorkingSetEx(GetCurrentProcess(), entries.as_mut_ptr().cast(), size_of_val(&entries[..]) as u32)
    } != 0;
    !ok || entries.iter().any(|e| locked_page(e[1]))
}

/// Takes `view` out of the working set, [`PIECE`] at a time with
/// [`PIECE_PAUSE`] between, each piece only while its range is still that
/// view (a mapping of that file from its base) and none of its pages is
/// locked in the working set: `VirtualUnlock` on a locked page would unlock
/// it, undoing a lock of the driver's; such a piece is left in. The pieces
/// skipped (must be 0) and those left in as locked.
///
/// The checks and the `VirtualUnlock` are not one step: the driver may unmap
/// the view between them and something else be mapped or allocated there.
/// The worst then is that pages of that other memory leave the working set
/// (and come back on their next touch, read again from the standby list or
/// their file): no content is changed, nothing is freed or written.
fn take_out(view: &View) -> (u64, u64) {
    use windows_sys::Win32::System::Memory::{MEM_MAPPED, VirtualUnlock};
    let Some(end) = view.base.checked_add(view.len) else { return (view.len.div_ceil(PIECE) as u64, 0) };
    let mut entries = Vec::with_capacity(PIECE / PAGE);
    let (mut at, mut locked) = (view.base, 0);
    while at < end {
        let n = PIECE.min(end - at);
        let still = [at, at + n - 1]
            .into_iter()
            .all(|a| query(a).is_some_and(|m| m.Type == MEM_MAPPED && m.AllocationBase as usize == view.base))
            && mapped_path(at).as_deref() == Some(view.path.as_str());
        if !still {
            return ((end - at).div_ceil(PIECE) as u64, locked);
        }
        if any_locked(at, n, &mut entries) {
            locked += 1;
        } else {
            // SAFETY: a view of the process's own file mapping, checked just
            // above, none of its pages locked; on memory that is not locked
            // the call fails (ERROR_NOT_LOCKED) and has taken the pages out
            // of the working set.
            unsafe { VirtualUnlock(at as *const _, n) };
        }
        at += n;
        std::thread::sleep(PIECE_PAUSE);
    }
    (0, locked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_valid_page_with_the_locked_bit_is_locked() {
        assert!(!locked_page(0));
        assert!(!locked_page(1 << 22), "not in the working set: the bit means nothing");
        assert!(!locked_page(1 | 1 << 15));
        assert!(locked_page(1 | 1 << 22));
        // A page of our own, touched and not locked: not locked.
        let page = vec![1u8; PAGE * 2];
        let at = (page.as_ptr() as usize).next_multiple_of(PAGE);
        let mut entries = Vec::new();
        assert!(!any_locked(at, PAGE, &mut entries));
    }

    #[test]
    fn the_switch_is_off_unless_asked() {
        assert_eq!(parse_mode(None), Mode::Off);
        assert_eq!(parse_mode(Some("0")), Mode::Off);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
        assert_eq!(parse_mode(Some("1")), Mode::Trim);
        assert_eq!(parse_mode(Some("ON")), Mode::Trim);
        assert_eq!(parse_mode(Some("report")), Mode::Report);
    }

    #[test]
    fn only_the_drivers_cache_files_are_views_of_it() {
        assert!(is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DXCache\abc_0.nvph"));
        assert!(is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\LocalLow\nvidia\dxcache\x.toc"));
        assert!(!is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\GLCache\x.bin"));
        assert!(!is_driver_cache(r"\Device\HarddiskVolume3\Games\leonida\cache\DXCache.bin"));
    }

    #[test]
    fn a_burst_is_looked_at_once_settled_and_not_before_the_cooldown() {
        let t = Instant::now();
        assert_eq!(burst_due(t, None), t + SETTLE);
        // A look long ago: the settle alone.
        assert_eq!(burst_due(t + COOLDOWN * 2, Some(t)), t + COOLDOWN * 2 + SETTLE);
        // A look just before: the cooldown from it.
        assert_eq!(burst_due(t, Some(t)), t + COOLDOWN);
    }

    /// On this machine: the walk ends, finds no view outside the cache's
    /// files, and a mapping of a file of ours is not one.
    #[test]
    fn the_walk_of_the_address_space_ends_and_keeps_only_cache_views() {
        let began = Instant::now();
        let views = find();
        assert!(views.iter().all(|v| is_driver_cache(&v.path) && v.len >= VIEW_LEAST));
        assert!(began.elapsed() < Duration::from_secs(30), "the walk took {:?}", began.elapsed());
        assert!(working_set().is_some_and(|w| w > 0));
    }
}
