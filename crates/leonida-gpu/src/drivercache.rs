//! The NVIDIA driver's own shader cache (DXCache): out of the working set
//! while the PC is short of RAM (`LEONIDA_DRIVER_CACHE_TRIM`), and read before
//! the world rather than in it (`LEONIDA_DRIVER_CACHE_WARM`, below).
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
//! A thread of the lowest priority looks for the views of
//! the cache ([`find`]: every allocation of the process, one query each where
//! the system answers for a whole allocation) and takes them out of
//! the working set, 16 MB at a time, each piece checked to still be that view
//! and to have no page locked in the working set first ([`take_out`]). By
//! default it does so only while the PC is short of RAM ([`on_low_ram`], the
//! first thing `crate::ram` asks for), at most every [`PRESSURE_EVERY_MS`], with
//! every view, as the driver has read some of their pages again since; it
//! sleeps otherwise. `LEONIDA_DRIVER_CACHE_TRIM=1` adds, for each view once:
//!
//! - [`LOOKS`] looks a minute apart from the first second of the frame
//!   meter (the views the driver maps as the world loads);
//! - one after a burst of pipelines made without a blob of ours (the driver
//!   compiles them and may map more of its cache), [`SETTLE`] after its first
//!   one, and no sooner than [`COOLDOWN`] after the last look.
//!
//! (A second pass over gigabytes of views would hold the working set's lock
//! while the title's threads fault pages in: worth it only for want of RAM.)
//! `LEONIDA_DRIVER_CACHE_TRIM=report`
//! looks and says, and takes nothing out; `0`: none of this. One INFO line a look
//! that found a new view or was asked for, with the working set before and after
//! it. Not on Wine.
//!
//! **Read before the world.** At the first shader it does not know, the driver
//! can map one of its files and read it whole, 60 s and more for one of 16 GB,
//! holding every other making of a pipeline meanwhile: the picture stands at the
//! first new shader met in play. (On an RTX 4070 Laptop, driver 621.40, with the
//! tests under the game's name: 1.6 s for the first one and 2.8 GB read of a file
//! of 4, already in the system's cache; 45 ms for the next, 5 to 10 once the view
//! had left the working set, which gave the 2.8 GB back.) So a tiny shader that is new at every start is
//! made on a thread of its own as the title makes its first pipelines
//! ([`warm`]), and that read, if there is one, falls in the loading. Nothing
//! waits for it. Only where the driver's folder has a file of [`LARGE`] or more
//! that is not mapped yet, and only with free RAM for what it may read
//! ([`ram_for`]): read with less, it would push the title's own pages out. The
//! views it maps are then taken out of the working set.
//!
//! The driver reads one file, the program's own, and not all of its folder. In
//! 223 of 223 starts of ours that took the read with none of the large ones mapped
//! (RTX 4070 Laptop, 22 GB of files), one view of 4 GB was there right behind the
//! new shader, which took 1.6 s in the middle and 6.6 at the most; what the title
//! made meanwhile was made as that ended. In the 5 that had the 4 GB mapped before,
//! it took 8 to 21 ms. While RAM for the whole folder was asked for, 37 of 270 starts
//! went without the read with 18 to 23 GB free, and in one of them a draw stood for
//! 2.3 s seven minutes into play.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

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
/// Of a piece's pages, one in this many is asked whether it is locked: a view
/// is locked whole or not at all, and the question for every page of gigabytes
/// takes the working set's lock for seconds.
const ASKED_OF: usize = 256;
const PIECE_PAUSE: Duration = Duration::from_millis(2);
/// The scheduled looks and the time between them.
const LOOKS: u32 = 5;
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// After the first pipeline of a burst, the wait before the look (the burst
/// goes on meanwhile), and the least time between two looks.
const SETTLE: Duration = Duration::from_secs(2);
const COOLDOWN: Duration = Duration::from_secs(5);
/// The least time between two passes asked for want of RAM, and where the last
/// look found no view at all.
const PRESSURE_EVERY_MS: u64 = 60_000;
const NOTHING_EVERY_MS: u64 = 300_000;
/// Free RAM under which a pass is asked for. (With commit alone short there is
/// none: a file's pages take no commit.)
const LOW_RAM: u64 = 2 << 30;

/// What the switch asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    /// Take the views out of the working set while the PC is short of RAM.
    Pressure,
    /// That, and each new view once at the scheduled looks and after bursts.
    Trim,
    /// Look and say only.
    Report,
}

fn parse_mode(word: Option<&str>) -> Mode {
    match word.map(str::to_ascii_lowercase).as_deref() {
        Some("1" | "on" | "true" | "yes") => Mode::Trim,
        Some("report") => Mode::Report,
        Some("0" | "off" | "false" | "no") => Mode::Off,
        _ => Mode::Pressure,
    }
}

/// `LEONIDA_DRIVER_CACHE_TRIM`: under pressure alone (unset), `1` (each view
/// once too), `report`, or `0` (off); read once.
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
/// A pass is asked for want of RAM, and when the last one was (ms of
/// `crate::host::now_ms`; 0: none yet).
static ASKED: AtomicBool = AtomicBool::new(false);
static ASKED_AT: AtomicU64 = AtomicU64::new(0);
/// The MB of views the last look found; [`NEVER`]: none was made.
static MAPPED_MB: AtomicU64 = AtomicU64::new(NEVER);
const NEVER: u64 = u64::MAX;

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
                match mode {
                    Mode::Pressure => tracing::debug!("driver shader cache: its views leave the working set only while the RAM is short"),
                    _ => tracing::info!(
                        ?mode,
                        "driver shader cache: its views are taken out of the working set once each, at {LOOKS} looks a \
                         minute apart and after bursts of pipelines made without a blob; the files stay as they are \
                         (LEONIDA_DRIVER_CACHE_TRIM)"
                    ),
                }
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
        && mode() != Mode::Pressure
        && !PENDING.swap(true, Relaxed)
    {
        worker.unpark();
    }
}

/// The PC is short of memory (`crate::ram`, once a second), with `physical`
/// bytes of RAM free: asks for a pass over the views where one is due and can
/// help. Whether it did, and the pass may bring RAM back: what costs more to
/// have again then waits a moment for it.
pub(crate) fn on_low_ram(physical: Option<u64>) -> bool {
    let Some(worker) = WORKER.get() else { return false };
    let (now, mapped) = (crate::host::now_ms(), MAPPED_MB.load(Relaxed));
    if mode() == Mode::Report || !pass_due(physical, now, ASKED_AT.load(Relaxed), mapped) {
        return false;
    }
    ASKED_AT.store(now.max(1), Relaxed);
    ASKED.store(true, Relaxed);
    worker.unpark();
    mapped != 0
}

/// Whether a pass is asked for at `now`, the last having been at `last` (ms; 0:
/// none) and the last look having found `mapped` MB.
fn pass_due(physical: Option<u64>, now: u64, last: u64, mapped: u64) -> bool {
    let every = if mapped == 0 { NOTHING_EVERY_MS } else { PRESSURE_EVERY_MS };
    physical.is_some_and(|free| free < LOW_RAM) && (last == 0 || now.saturating_sub(last) >= every)
}

/// The MB of the driver's cache mapped when last looked at.
pub(crate) fn mapped_mb() -> Option<u64> {
    Some(MAPPED_MB.load(Relaxed)).filter(|&mb| mb != NEVER)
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
/// system gives it (`\Device\HarddiskVolumeN\...\NVIDIA\DXCache\x.nvph`), or
/// under the folder that one is a link to.
fn is_driver_cache(path: &str) -> bool {
    static LINKED: OnceLock<Option<String>> = OnceLock::new();
    let linked = LINKED.get_or_init(|| linked_folder(&std::fs::canonicalize(folder()?).ok()?));
    in_driver_cache(path, linked.as_deref())
}

fn in_driver_cache(path: &str, linked: Option<&str>) -> bool {
    let path = path.to_ascii_lowercase();
    // The path past the volume's name.
    let under = path.strip_prefix("\\device\\").and_then(|p| p.find('\\').map(|at| &p[at..]));
    path.contains("\\nvidia\\dxcache\\") || linked.zip(under).is_some_and(|(folder, path)| path.starts_with(folder))
}

/// The driver's cache folder.
fn folder() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("LOCALAPPDATA")?).join("NVIDIA").join("DXCache"))
}

/// `folder`, resolved (`\\?\D:\cache\dx`), as a mapped file's path has it past
/// its volume's name: `\cache\dx\`. None for a drive's root, which would take
/// every file on it.
fn linked_folder(folder: &std::path::Path) -> Option<String> {
    let text = folder.to_str()?.to_ascii_lowercase();
    let (_, under) = text.strip_prefix("\\\\?\\")?.split_once(':')?;
    let under = under.trim_end_matches('\\');
    (!under.is_empty()).then(|| format!("{under}\\"))
}

fn run(mode: Mode) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
    // SAFETY: this thread's own priority. Lowest, not idle: a thread of idle
    // priority holding the working set's lock (in `VirtualUnlock`) could be
    // kept off the processor by busy threads while the title's threads wait
    // for that lock to fault pages in.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    let mut done: Vec<View> = Vec::new();
    let mut looks = if mode == Mode::Pressure { LOOKS } else { 0 };
    let mut next_look = Instant::now() + LOOK_EVERY;
    let mut burst: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    loop {
        let now = Instant::now();
        if ASKED.swap(false, Relaxed) {
            look(mode, &mut done, When::ShortOfRam);
            // Its pages went: what waits for memory looks again now.
            crate::pipeline::headroom::invalidate();
            last = Some(Instant::now());
            continue;
        }
        if burst.is_none() && PENDING.load(Relaxed) {
            burst = Some(now);
        }
        if looks < LOOKS && now >= next_look {
            looks += 1;
            next_look = now + LOOK_EVERY;
            look(mode, &mut done, When::Scheduled(looks));
            last = Some(Instant::now());
            continue;
        }
        if let Some(b) = burst {
            let due = burst_due(b, last);
            if now >= due {
                PENDING.store(false, Relaxed);
                burst = None;
                look(mode, &mut done, When::Burst);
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

/// Why a look is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Scheduled(u32),
    Burst,
    /// Every view goes, those taken out before too.
    ShortOfRam,
    /// The driver was made to read its cache ([`warm`]).
    Read,
}

/// One look: the views found, the new ones taken out (or only said, in
/// report), and its line where a view was new or the look was no burst's.
fn look(mode: Mode, done: &mut Vec<View>, when: When) {
    let began = Instant::now();
    let views = find();
    MAPPED_MB.store(mapped(&views), Relaxed);
    if when == When::ShortOfRam {
        done.clear();
    }
    done.retain(|v| views.contains(v));
    let fresh: Vec<View> = views.iter().filter(|v| !done.contains(v)).cloned().collect();
    let before = working_set();
    let (mut skipped, mut locked) = (0, 0);
    if matches!(mode, Mode::Trim | Mode::Pressure) {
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
    if fresh.is_empty() && when == When::Burst {
        return;
    }
    let after = working_set();
    let mb = |b: Option<u64>| b.map_or_else(|| "?".to_owned(), |b| (b >> 20).to_string());
    let mapped: u64 = views.iter().map(|v| v.len as u64).sum();
    let when = match when {
        When::Scheduled(n) => format!("look {n} of {LOOKS}"),
        When::Burst => "after pipelines made without a blob".to_owned(),
        When::ShortOfRam => "the PC being short of RAM".to_owned(),
        When::Read => "once read before the world".to_owned(),
    };
    tracing::info!(
        "driver shader cache (LEONIDA_DRIVER_CACHE_TRIM {mode:?}), {when}: {} views of {} MB mapped, {} new{}; pieces \
         skipped as the range was no longer that view {skipped} (must be 0), left in as some page was locked \
         {locked}; working set {} MB before, {} MB after; \
         since the start {} views ({} MB) taken out; {} ms",
        views.len(),
        mapped >> 20,
        fresh.len(),
        match mode {
            Mode::Trim | Mode::Pressure if !fresh.is_empty() => " taken out of the working set",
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
/// (`QueryWorkingSetEx`, of the first of every [`ASKED_OF`]); a failed query
/// counts as locked (left in).
fn any_locked(at: usize, n: usize, entries: &mut Vec<[usize; 2]>) -> bool {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    entries.clear();
    entries.extend((0..n.div_ceil(PAGE)).step_by(ASKED_OF).map(|i| [at + i * PAGE, 0]));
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
    let mut entries = Vec::with_capacity((PIECE / PAGE).div_ceil(ASKED_OF));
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

/// A file of the driver's worth reading before the world: its read takes
/// seconds. (Smaller ones are read in passing.)
const LARGE: u64 = 1 << 30;
/// Free RAM besides the file the driver may read.
const MARGIN: u64 = 256 << 20;

/// What `LEONIDA_DRIVER_CACHE_WARM` asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Warm {
    Off,
    /// Whatever the files and the RAM.
    On,
    Auto,
}

fn parse_warm(word: Option<&str>) -> Warm {
    match word.map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "off" | "false" | "no") => Warm::Off,
        Some("1" | "on" | "true" | "yes") => Warm::On,
        _ => Warm::Auto,
    }
}

/// The driver's files of [`LARGE`] or more that are not mapped: their bytes, and
/// the largest's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Files {
    others: u64,
    largest: u64,
}

impl Files {
    /// `files` (name, size) of the folder, `views` those mapped. (By their names
    /// alone: the folder may be a link.)
    fn of(files: &[(String, u64)], views: &[View]) -> Files {
        let mut out = Files::default();
        let mapped = |name: &str| views.iter().any(|v| v.path.rsplit('\\').next().is_some_and(|leaf| leaf.eq_ignore_ascii_case(name)));
        for (_, size) in files.iter().filter(|(name, size)| *size >= LARGE && !mapped(name)) {
            out.others = out.others.saturating_add(*size);
            out.largest = out.largest.max(*size);
        }
        out
    }
}

/// The free RAM the driver's read of one of its `files` needs: the largest is the
/// most it can be (which one is the program's own, their names do not say). None
/// where nothing large is left to read.
///
/// Not the RAM for all of them ("Read before the world"): the folder has every
/// program's files, 87 GB on one PC, where the read was given up nearly always.
fn ram_for(files: Files) -> Option<u64> {
    (files.largest != 0).then(|| files.largest.saturating_add(MARGIN))
}

/// What the driver did for a new shader, by the views of its cache before and
/// after: for the log.
fn read_said(before: &[View], after: &[View]) -> String {
    let was = mapped(before);
    let fresh: Vec<View> = after.iter().filter(|v| !before.contains(v)).cloned().collect();
    match fresh.len() {
        0 if before.is_empty() => "the driver mapped none of its files for it".to_owned(),
        0 => format!("the driver mapped nothing more for it, {was} MB of its files being mapped before"),
        n => format!("the driver mapped {n} of its files for it, {} MB ({was} MB were mapped before)", mapped(&fresh)),
    }
}

/// The files of the driver's folder and their sizes; none if it cannot be read.
fn listed(folder: &std::path::Path) -> Option<Vec<(String, u64)>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let file = |e: std::fs::DirEntry| Some((e.file_name().into_string().ok()?, e.metadata().ok()?.len()));
    Some(entries.flatten().filter_map(file).collect())
}

/// Has the driver read its cache now, on a thread of its own, where the module
/// comment says ("Read before the world"): called once, as the title makes its
/// first pipeline (`crate::pipeline::make`). Nothing waits for it.
pub(crate) fn warm() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let warm = parse_warm(leonida_core::switch::word(
            "LEONIDA_DRIVER_CACHE_WARM",
            &["0", "off", "false", "no", "1", "on", "true", "yes", "auto"],
        ));
        if warm == Warm::Off || crate::host::on_wine() {
            return;
        }
        if let Err(error) = std::thread::Builder::new().name("leonida-cache-read".into()).spawn(move || read_ahead(warm)) {
            tracing::debug!(%error, "driver shader cache: no thread to have it read before the world");
        }
    });
}

/// A draw stood `waited` for its pipeline: says, from a thread of its own, how much of
/// the driver's cache is mapped now and was at the look before. More now: the driver
/// read a file of it meanwhile, and that is what the draw stood for. Eight times a run
/// at the most (each look goes through the process's allocations).
pub(crate) fn after_a_long_wait(waited: Duration) {
    const MOST: u64 = 8;
    static SAID: AtomicU64 = AtomicU64::new(0);
    if crate::host::on_wine() || SAID.fetch_add(1, Relaxed) >= MOST {
        return;
    }
    let ms = waited.as_millis() as u64;
    let spawned = std::thread::Builder::new().name("leonida-cache-look".into()).spawn(move || {
        let now = mapped(&find());
        let before = MAPPED_MB.swap(now, Relaxed);
        tracing::info!("driver shader cache: after a wait of {ms} ms for a pipeline, {}", waited_said(before, now));
    });
    if let Err(error) = spawned {
        tracing::debug!(%error, "driver shader cache: no thread to look at it after a long wait");
    }
}

/// The MB of `views`.
fn mapped(views: &[View]) -> u64 {
    views.iter().map(|v| v.len as u64).sum::<u64>() >> 20
}

/// [`after_a_long_wait`]'s words for `before` ([`NEVER`]: nobody looked) and `now` MB.
fn waited_said(before: u64, now: u64) -> String {
    match before {
        NEVER => format!("{now} MB of it are mapped (no look before)"),
        before if now > before => format!("{now} MB of it are mapped, {before} at the look before: the driver read it meanwhile"),
        before => format!("{now} MB of it are mapped, {before} at the look before: it was not the driver's read of it"),
    }
}

fn read_ahead(warm: Warm) {
    if !crate::host::host().is_some_and(crate::host::Host::is_discrete_nvidia) {
        return;
    }
    let mb = |b: u64| b >> 20;
    let Some(files) = folder().and_then(|f| listed(&f)) else {
        tracing::info!("driver shader cache: its folder cannot be read; it is not read before the world (LEONIDA_DRIVER_CACHE_WARM)");
        return;
    };
    let before = find();
    MAPPED_MB.store(mapped(&before), Relaxed);
    let files = Files::of(&files, &before);
    let free = crate::host::available_physical_ram().unwrap_or(0);
    if warm == Warm::Auto {
        let Some(needed) = ram_for(files) else { return };
        if free < needed {
            tracing::info!(
                free_mb = mb(free),
                needed_mb = mb(needed),
                files_mb = mb(files.others),
                largest_mb = mb(files.largest),
                "driver shader cache: large, and too little RAM free to have it read before the world: the first new \
                 shader in play can stand for it (LEONIDA_DRIVER_CACHE_WARM)"
            );
            return;
        }
    }
    let began = Instant::now();
    let made = crate::indirect::new_every_start();
    let ms = began.elapsed().as_millis() as u64;
    let after = find();
    MAPPED_MB.store(mapped(&after), Relaxed);
    tracing::info!(
        ok = made.is_ok(),
        ms,
        files_mb = mb(files.others),
        largest_mb = mb(files.largest),
        free_mb = mb(free),
        "driver shader cache: a new shader made before the world, for what the driver reads at the first one: {} \
         (LEONIDA_DRIVER_CACHE_WARM)",
        read_said(&before, &after)
    );
    if matches!(mode(), Mode::Pressure | Mode::Trim) {
        look(mode(), &mut Vec::new(), When::Read);
    }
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
    fn unset_the_views_leave_only_under_pressure() {
        assert_eq!(parse_mode(None), Mode::Pressure);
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
    fn a_cache_moved_behind_a_link_is_still_the_drivers() {
        let linked = linked_folder(std::path::Path::new(r"\\?\D:\Caches\NV"));
        assert_eq!(linked.as_deref(), Some(r"\caches\nv\"));
        let mapped = |path| in_driver_cache(path, linked.as_deref());
        assert!(mapped(r"\Device\HarddiskVolume7\Caches\NV\abc_0.nvph"));
        assert!(!mapped(r"\Device\HarddiskVolume7\Caches\NV2\abc_0.nvph"));
        assert!(!mapped(r"\Device\HarddiskVolume7\Games\Caches\NV\abc_0.nvph"));
        assert!(!in_driver_cache(r"\Device\HarddiskVolume7\Caches\NV\abc_0.nvph", None));
        // A drive's root would take every file on it; a share has no drive.
        assert_eq!(linked_folder(std::path::Path::new(r"\\?\D:\")), None);
        assert_eq!(linked_folder(std::path::Path::new(r"\\?\UNC\server\share\NV")), None);
    }

    #[test]
    fn a_pass_for_want_of_ram_is_asked_once_a_minute_at_most() {
        let low = Some(LOW_RAM - 1);
        assert!(pass_due(low, 5, 0, NEVER), "the first one");
        assert!(!pass_due(Some(LOW_RAM), 5, 0, NEVER) && !pass_due(None, 5, 0, NEVER));
        assert!(!pass_due(low, 1_000 + PRESSURE_EVERY_MS - 1, 1_000, 16_384));
        assert!(pass_due(low, 1_000 + PRESSURE_EVERY_MS, 1_000, 16_384));
        // Where there was nothing to take out, less often.
        assert!(!pass_due(low, 1_000 + PRESSURE_EVERY_MS, 1_000, 0));
        assert!(pass_due(low, 1_000 + NOTHING_EVERY_MS, 1_000, 0));
    }

    fn cache_view(path: &str, len: usize) -> View {
        View { base: 0x10000, len, path: path.into() }
    }

    #[test]
    fn only_large_files_not_mapped_yet_are_worth_a_read_with_ram_for_the_largest() {
        const GB: u64 = 1 << 30;
        let file = |name: &str, gb: u64| (name.to_owned(), gb * GB);
        // Small files, or none: nothing to do.
        let small = Files::of(&[("a.nvph".into(), LARGE - 1), ("b.toc".into(), 4096)], &[]);
        assert_eq!((small, ram_for(small)), (Files::default(), None));
        // None mapped: any of them may be the one that is read, and only one is.
        let files = [file("a.nvph", 16), file("b.nvph", 8), file("c.nvph", 1)];
        let first = Files::of(&files, &[]);
        assert_eq!(first, Files { others: 25 * GB, largest: 16 * GB });
        assert_eq!(ram_for(first), Some(16 * GB + MARGIN));
        // One mapped (a view may be of a part of it): the largest of the others.
        let views = [cache_view(r"\Device\HarddiskVolume3\x\NVIDIA\DXCache\A.nvph", 64 << 20)];
        let second = Files::of(&files, &views);
        assert_eq!(second, Files { others: 9 * GB, largest: 8 * GB });
        assert_eq!(ram_for(second), Some(8 * GB + MARGIN));
        // All mapped.
        let views = ["a", "b", "c"].map(|n| cache_view(&format!("\\Device\\v\\NVIDIA\\DXCache\\{n}.nvph"), 1 << 30));
        assert_eq!(ram_for(Files::of(&files, &views)), None);
    }

    /// The starts the read was given up at though the RAM was there: ten files, 22 GB with 4
    /// the largest, and 18 to 23 GB free; and nine of 8 GB with 36 free.
    #[test]
    fn a_folder_larger_than_the_free_ram_is_no_reason_against_the_read() {
        const GB: u64 = 1 << 30;
        let mut files = vec![("0.nvph".to_owned(), 4 * GB)];
        files.extend((1..10).map(|n| (format!("{n}.nvph"), 2 * GB)));
        let ours = Files::of(&files, &[]);
        assert_eq!(ours.others, 22 * GB);
        let needed = ram_for(ours).expect("a read");
        assert!(needed > 4 * GB && needed <= 18_481 << 20, "{needed}");
        let many: Vec<_> = (0..9).map(|n| (format!("{n}.nvph"), 8 * GB)).collect();
        let needed = ram_for(Files::of(&many, &[])).expect("a read");
        assert!(needed > 8 * GB && needed <= 36 * GB, "{needed}");
    }

    #[test]
    fn the_line_says_whether_the_driver_read_its_cache() {
        let a = View { base: 0x1_0000, len: 64 << 20, path: "a".into() };
        let b = View { base: 0x9000_0000, len: 4 << 30, path: "b".into() };
        let said = |before: &[&View], after: &[&View]| {
            let [before, after] = [before, after].map(|v| v.iter().map(|v| (*v).clone()).collect::<Vec<_>>());
            read_said(&before, &after)
        };
        assert_eq!(said(&[], &[]), "the driver mapped none of its files for it");
        assert_eq!(said(&[], &[&b]), "the driver mapped 1 of its files for it, 4096 MB (0 MB were mapped before)");
        assert_eq!(said(&[&a], &[&a, &b]), "the driver mapped 1 of its files for it, 4096 MB (64 MB were mapped before)");
        assert_eq!(said(&[&a], &[&a]), "the driver mapped nothing more for it, 64 MB of its files being mapped before");
    }

    #[test]
    fn a_long_wait_is_put_down_to_the_drivers_read_only_where_more_is_mapped() {
        assert_eq!(waited_said(0, 4096), "4096 MB of it are mapped, 0 at the look before: the driver read it meanwhile");
        assert_eq!(
            waited_said(4096, 4096),
            "4096 MB of it are mapped, 4096 at the look before: it was not the driver's read of it"
        );
        assert_eq!(waited_said(NEVER, 64), "64 MB of it are mapped (no look before)");
    }

    #[test]
    fn the_read_before_the_world_is_automatic_unless_said_otherwise() {
        assert_eq!([None, Some("auto"), Some("0"), Some("OFF"), Some("1")].map(parse_warm), [
            Warm::Auto,
            Warm::Auto,
            Warm::Off,
            Warm::Off,
            Warm::On
        ]);
    }

    /// On this PC's card (said): what a shader new at every start costs, what the
    /// driver maps for it, and the RAM its views give back; it makes one more
    /// after that. The driver's cache goes by the program's name: only a copy of
    /// the tests named `leonida.exe` meets the game's.
    #[test]
    #[ignore = "requires a D3D12 device; reads what the driver reads"]
    fn a_new_shader_is_made_before_and_after_the_caches_views_leave_the_working_set() {
        let host = crate::host::host().expect("a D3D12 device");
        let files = folder().and_then(|f| listed(&f)).unwrap_or_default();
        let large: Vec<u64> = files.iter().map(|f| f.1 >> 20).filter(|&mb| mb >= LARGE >> 20).collect();
        eprintln!("NVIDIA {}, large files (MB) {large:?}", host.is_discrete_nvidia());
        for _ in 0..2 {
            let before = find().len();
            let began = Instant::now();
            crate::indirect::new_every_start().expect("made");
            let after = find();
            let mapped = after.iter().map(|v| v.len >> 20).collect::<Vec<_>>();
            eprintln!("made in {:?}; views {before} before, after (MB) {mapped:?}", began.elapsed());
        }
        for view in find() {
            let (began, before) = (Instant::now(), working_set().unwrap_or(0));
            let (skipped, locked) = take_out(&view);
            let after = working_set().unwrap_or(0);
            let [size, before, after] = [view.len as u64, before, after].map(|b| b >> 20);
            eprintln!("{size} MB out in {:?}: working set {before} to {after} MB, {locked} pieces locked", began.elapsed());
            assert_eq!(skipped, 0, "the range is still the view's");
        }
        let began = Instant::now();
        crate::indirect::new_every_start().expect("made after its cache's pages left the working set");
        eprintln!("made in {:?} after", began.elapsed());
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
