//! Which of the host's processors the title runs on.
//!
//! The console is uniform: eight cores of one kind with two hardware
//! threads each, seven of them the title's, which are the fourteen
//! processors its masks count. The title places its threads by those
//! numbers with `SetThreadGroupAffinity`, its only placement call (the five
//! recording threads share 8 to 12). On the console that only keeps groups
//! of threads apart; it says nothing about which of a host's cores are the
//! better ones, and a host has kinds: cores with a larger shared cache, or
//! cores of a faster class.
//!
//! `LEONIDA_CORES` says what is done; unset, `free` on a hybrid processor
//! (cores of two classes or more) and `fast` on the others, which binds only
//! where the cores' shared caches differ or are several:
//! - `fast`: the threads that run the title are bound to the
//!   host's better cores ([`better`]), with the layer's threads that do a
//!   frame's work beside them, and the title's masks are not passed on: the
//!   host's scheduler spreads those threads over those cores. Every other
//!   thread runs on all the processors the process was started with, so
//!   that compiles and writes do not take processors from the title's
//!   threads while the others idle: the layer's pipeline workers, its
//!   writers and watchers, the emulated console units (storage, XMA), and
//!   the host libraries' threads (the host D3D12's, the card driver's, the
//!   host's thread pool). The process itself is not bound: a thread's mask
//!   must lie inside its process's. A new thread starts with its process's
//!   mask, not its creator's (on Windows; Wine's server does the same), so
//!   each thread is bound by itself, before it runs anything of its own:
//!   - the title's main thread first thing (`spawn_main`'s start, [`title_thread`]);
//!   - every thread a title image creates: the title's `CreateThread` is
//!     this module's, which creates it suspended and binds it ([`CreateThread`]);
//!   - the layer's threads that run title code (the task queues' workers,
//!     delayed deliveries and completions, input callbacks, suspend
//!     routines) as each starts ([`title_thread`]);
//!   - the layer's frame threads as each starts (`leonida_gpu::on_frame_thread`).
//!
//!   A mask a title image gives a thread with `SetThreadAffinityMask` (the
//!   video library's, for its own threads: one console processor) is not
//!   passed on either ([`SetThreadAffinityMask`]): it would take the thread
//!   off those cores, or put it on one processor of them.
//!
//!   A thread the card driver starts from the host's own side under Proton
//!   is not a Windows thread: it takes its creator's mask (Linux), which is
//!   all of the process's processors unless a bound thread created it. A host
//!   whose cores are all alike to the process binds nothing.
//! - `title`: the process is not bound, and a mask of console processors is
//!   translated: each console processor is one host core, taken in the
//!   host's order, and the thread may run on every hardware thread of the
//!   cores its mask names. (The call as it was put the five recording
//!   threads on two cores and a half on Windows, which numbers a core's two
//!   hardware threads next to each other: the other hardware thread of a
//!   recording thread's core busy for 76 to 84% of its running time, kernel
//!   traces.) A host that cannot give each console processor
//!   a core of its own gets no placement.
//! - `free`: nothing is bound and no mask is passed on.
//!
//! On an Intel hybrid processor (CPUID, 12th generation on: [`intel_hybrid`])
//! with `LEONIDA_CORES` unset, `free` keeps the threads off the low-power
//! efficiency cores of the system die, under no third-level cache with the
//! others ([`low_power`]), where the others still give every console processor
//! one: the title's threads and the layer's frame threads are given the other
//! processors as a preference (CPU sets, which the host's scheduler may pass
//! over), never a mask, with `LEONIDA_HYBRID_THREADS=1` (off by default).
#![allow(non_snake_case)]
// Title code calls this through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};

use crate::modules::files::host;
use crate::{HleModule, hle_export};

/// `GROUP_AFFINITY`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GroupAffinity {
    mask: usize,
    group: u16,
    reserved: [u16; 3],
}

/// Processors the console gives a title, numbered from 0.
const CONSOLE_PROCESSORS: usize = 14;

/// Why the host has no core for each console processor.
#[derive(Clone, Copy)]
enum NoCores {
    /// The host would not describe its cores.
    NotTold,
    /// Its processors are in more than one group: a thread's mask names
    /// processors of one group only.
    Groups,
    /// It has this many cores of its fastest kind, fewer than the console
    /// has processors.
    Few(usize),
}

/// The host's cores of its fastest kind in the host's order, as the mask of
/// each core's processors: the first [`CONSOLE_PROCESSORS`] of them, one
/// for each console processor.
fn cores() -> &'static Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    static CORES: OnceLock<Result<[u64; CONSOLE_PROCESSORS], NoCores>> = OnceLock::new();
    CORES.get_or_init(|| {
        let cores = host_cores();
        match &cores {
            Ok(cores) => tracing::info!(
                "thread placement: a console processor is a host core; console processors 0 to {} are the host's \
                 processors {}",
                CONSOLE_PROCESSORS - 1,
                cores.iter().map(|&core| listed(core)).collect::<Vec<_>>().join(", ")
            ),
            Err(why) => tracing::info!(
                "thread placement: the host has no core for each of the console's {CONSOLE_PROCESSORS} processors \
                 ({}); the title's placement of its threads is not passed on",
                match why {
                    NoCores::NotTold => "it would not describe its cores".to_owned(),
                    NoCores::Groups => "its processors are in more than one group".to_owned(),
                    NoCores::Few(cores) => format!("it has {cores} cores of its fastest kind"),
                }
            ),
        }
        cores
    })
}

/// `RelationProcessorCore`.
const CORE: u32 = 0;
/// `RelationCache`.
const CACHE: u32 = 2;

/// The host's description of itself by `relation`
/// (`GetLogicalProcessorInformationEx`): of each entry, its bytes.
fn described(relation: u32) -> Option<Vec<Vec<u8>>> {
    let describe = host!("kernel32.dll", "GetLogicalProcessorInformationEx": extern "system" fn(u32, *mut u8, *mut u32) -> i32);
    let mut len = 0u32;
    describe(relation, std::ptr::null_mut(), &mut len);
    // (In 8-byte words: the entries hold 8-byte masks.)
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    if len == 0 || describe(relation, words.as_mut_ptr().cast(), &mut len) == 0 {
        return None;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take(len as usize).collect();
    let mut entries = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = word(&bytes, at + 4, 4) as usize;
        if size < 8 || at + size > bytes.len() {
            return None;
        }
        if word(&bytes, at, 4) as u32 == relation {
            entries.push(bytes[at..at + size].to_vec());
        }
        at += size;
    }
    Some(entries)
}

/// The `n` bytes of `bytes` at `at` as a number.
fn word(bytes: &[u8], at: usize, n: usize) -> u64 {
    bytes[at..at + n].iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b))
}

/// The host's cores: of each, its efficiency class and its processors.
fn classed_cores() -> Result<Vec<(u8, u64)>, NoCores> {
    /// A `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` of a core with one group:
    /// relationship and size, flags, efficiency class, 20 reserved bytes,
    /// the group count at 30, the group's mask at 32 and its number at 40.
    const ENTRY: usize = 48;
    let mut found = Vec::new();
    for entry in described(CORE).ok_or(NoCores::NotTold)? {
        if entry.len() < ENTRY {
            return Err(NoCores::NotTold);
        }
        if word(&entry, 30, 2) != 1 || word(&entry, 40, 2) != 0 {
            return Err(NoCores::Groups);
        }
        found.push((entry[9], word(&entry, 32, 8)));
    }
    Ok(found)
}

/// The processors under the largest L3 cache(s), restricted to the fastest core class.
///
/// On symmetric multi-CCD CPUs, equally sized L3 domains would otherwise be
/// unioned and disable `fast` placement. Pick the lowest-numbered domain only
/// when it can provide all console processors; otherwise preserve the union.
fn largest_cache_mask(caches: &[(u64, u64)], fast: u64) -> u64 {
    let largest = caches
        .iter()
        .filter(|(_, mask)| *mask & fast != 0)
        .map(|(size, _)| *size)
        .max();
    let Some(largest) = largest else {
        return 0;
    };
    let mut masks: Vec<u64> = caches
        .iter()
        .filter(|(size, mask)| *size == largest && *mask & fast != 0)
        .map(|(_, mask)| *mask & fast)
        .collect();
    masks.sort_unstable();
    masks.dedup();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if masks.len() > 1
        && let Some(mask) = masks
            .iter()
            .copied()
            .find(|mask| mask.count_ones() >= CONSOLE_PROCESSORS as u32)
    {
        return mask;
    }
    masks.into_iter().fold(0, |all, mask| all | mask)
}

/// The host's better cores, as a mask of their processors: of its cores of
/// the fastest class, those under the largest third-level cache where cache
/// sizes differ, or one sufficiently large domain when equal-sized L3 caches
/// span multiple CCDs; otherwise all of that class. `None` where the host
/// does not describe its cores or has several processor groups.
fn better() -> Option<u64> {
    let cores = classed_cores().ok()?;
    let fastest = cores.iter().map(|core| core.0).max()?;
    let fast = cores.iter().filter(|core| core.0 == fastest).fold(0, |all, core| all | core.1);
    let under = largest_cache_mask(&third_level(fast), fast);
    Some(if under & fast != 0 { under & fast } else { fast })
}

/// (size, the processors under it) of each third-level cache over some of `over`.
fn third_level(over: u64) -> Vec<(u64, u64)> {
    /// A cache's entry: its level at 8, its size at 12, its processors'
    /// mask at 40 and their group at 48.
    const ENTRY: usize = 56;
    described(CACHE)
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry.len() >= ENTRY && entry[8] == 3 && word(entry, 48, 2) == 0)
        .map(|entry| (word(entry, 12, 4), word(entry, 40, 8)))
        .filter(|cache| cache.1 & over != 0)
        .collect()
}

/// What `LEONIDA_CORES` asks for (the module's text).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Fast,
    Title,
    Free,
}

/// The mode, read when first asked ([`start`]).
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = parse_mode(std::env::var_os("LEONIDA_CORES").as_deref(), || {
            classed_cores().is_ok_and(|cores| hybrid(&cores))
        });
        if mode == Mode::Free {
            tracing::info!("thread placement: free (LEONIDA_CORES); nothing is bound");
        }
        mode
    })
}

/// Whether the host's cores (class, processors) are of more than one class.
fn hybrid(cores: &[(u8, u64)]) -> bool {
    cores.iter().any(|core| core.0 != cores[0].0)
}

/// `LEONIDA_CORES` (`fast`, `title` or `free`), as [`leonida_core::switch::word`]
/// reads it. Anything else is the default: [`Mode::Free`] on a `hybrid`
/// processor (measured on Intel's, where the title's threads then use the
/// efficiency cores too), else [`Mode::Fast`] (a processor with several
/// caches was not measured free).
fn parse_mode(value: Option<&std::ffi::OsStr>, hybrid: impl FnOnce() -> bool) -> Mode {
    match leonida_core::switch::word_in("LEONIDA_CORES", value, &["fast", "title", "free"]) {
        Some("title") => Mode::Title,
        Some("free") => Mode::Free,
        Some("fast") => Mode::Fast,
        _ if hybrid() => Mode::Free,
        _ => Mode::Fast,
    }
}

/// Reads the mode and, in [`Mode::Fast`], which processors threads are
/// bound to, and has the layer's frame threads bound as they start. Called
/// once, before any title code runs.
pub fn start() {
    if bound_to().is_none() && preferred().is_some() {
        leonida_gpu::on_frame_thread(frame_thread);
    }
    if bound_to().is_some() {
        leonida_gpu::on_frame_thread(frame_thread);
        if worker_cores().is_some() {
            leonida_gpu::pipeline::on_worker_cores(place_worker, unpin_worker);
        }
        #[cfg(feature = "diagnostics")]
        leonida_gpu::on_report(report);
    }
}

/// The processors of a hybrid processor's slower cores (its efficiency cores) within the process's, where the
/// pipeline workers go in play (`leonida_gpu::pipeline::on_worker_cores`), and the process's processors, where
/// they go back while the title loads. `None` on a processor with one kind of core (an X3D's cache-less cores
/// are of the same kind: nothing changes there), with fewer than 4 processors of either kind, with
/// `LEONIDA_PIPELINE_ECORES=0`, or where the host does not describe its cores.
///
/// Adapted from skuza-oss/vodka `aa9281b` and later (GPL-3.0-or-later): `spare_cores`, `background_ecores_mask`; here
/// the slower cores are those of a lower efficiency class only, never the ones away from the larger cache.
fn worker_cores() -> Option<(usize, usize)> {
    static CORES: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    *CORES.get_or_init(|| {
        if !ecores_on(std::env::var("LEONIDA_PIPELINE_ECORES").ok().as_deref()) {
            tracing::info!("thread placement: the pipeline workers stay on every processor in play (LEONIDA_PIPELINE_ECORES=0)");
            return None;
        }
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            return None;
        }
        let cores = classed_cores().ok()?;
        let slow = slower_cores(&cores, allowed as u64)?;
        tracing::info!(
            efficiency_cores = listed(slow),
            "thread placement: in play the pipeline workers run on the processor's efficiency cores, off the title's \
             (LEONIDA_PIPELINE_ECORES=0 keeps them on every processor)"
        );
        Some((slow as usize, allowed))
    })
}

/// The processors of a hybrid processor's efficiency cores ([`slower_cores`]) among the whole system's,
/// whatever `LEONIDA_PIPELINE_ECORES` says; 0 on a processor with one kind of core, with fewer than 4 of
/// either kind, or where the host does not describe its cores. Read once. For the DirectStorage overflow
/// workers (`dstorage`, `LEONIDA_DSTORAGE_BURST`), which a hybrid processor does not get.
pub(crate) fn efficiency_processors() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        classed_cores().ok().and_then(|cores| slower_cores(&cores, u64::MAX)).map_or(0, |slow| slow.count_ones() as usize)
    })
}

/// The CPU sets of the efficiency cores the storage workers are given in play (`dstorage`,
/// `LEONIDA_STORAGE_ECORES`): those of [`beside`] within the process's processors. None where there are none, or
/// where the host has no CPU sets. Read once.
fn storage_sets() -> Option<&'static [u32]> {
    static SETS: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    SETS.get_or_init(|| {
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            return None;
        }
        let cores = beside(&classed_cores().ok()?, &third_level(u64::MAX), allowed as u64)?;
        let sets = cpu_sets_of(cores).filter(|sets| sets.len() == cores.count_ones() as usize)?;
        tracing::info!(efficiency_cores = listed(cores), "thread placement: the storage workers' in play (LEONIDA_STORAGE_ECORES)");
        Some(sets)
    })
    .as_deref()
}

/// Of `cores` (class, processors) within `allowed`, a hybrid processor's efficiency cores that share a third-level
/// cache (`caches`: size, processors) with its performance cores ([`slower_cores`]): those of a Core Ultra's system
/// die share none, and are far slower. None with fewer than 4 of them.
fn beside(cores: &[(u8, u64)], caches: &[(u64, u64)], allowed: u64) -> Option<u64> {
    let near = slower_cores(cores, allowed)? & !low_power(cores, caches);
    (near.count_ones() >= 4).then_some(near)
}

/// Whether [`storage_worker`] does anything here.
pub(crate) fn has_storage_cores() -> bool {
    storage_sets().is_some()
}

/// Has the calling storage worker prefer the efficiency cores (`slow`; CPU sets, no mask), or any core again.
pub(crate) fn storage_worker(slow: bool) {
    let Some(sets) = storage_sets() else { return };
    select(current_thread(), if slow { sets } else { &[] });
}

/// `LEONIDA_PIPELINE_ECORES`: on unless `0`, `off` or `false`.
fn ecores_on(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("0" | "off" | "false"))
}

/// The processors (within `allowed`) of the cores of `cores` (efficiency class, processors) of the class
/// just below the fastest: the efficiency cores, not a third class of low-power ones (a processor with
/// low-power efficiency cores on its system die, far slower). `None` where all are of one class, or either
/// kind has fewer than 4 processors there.
fn slower_cores(cores: &[(u8, u64)], allowed: u64) -> Option<u64> {
    let fastest = cores.iter().map(|core| core.0).max()?;
    let next = cores.iter().map(|core| core.0).filter(|&class| class < fastest).max()?;
    let of = |wanted: u8| cores.iter().filter(|core| core.0 == wanted).fold(0u64, |all, core| all | core.1) & allowed;
    let (fast, slow) = (of(fastest), of(next));
    (slow.count_ones() >= 4 && fast.count_ones() >= 4).then_some(slow)
}

/// Puts pipeline worker `thread` (a handle with the rights to set its affinity) back on all of the process's
/// processors: a title thread waits for the pipeline it makes on the efficiency cores ([`worker_cores`]).
fn unpin_worker(thread: usize) {
    let Some((_, allowed)) = worker_cores() else { return };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    let _ = set(thread as *mut c_void, allowed);
}

/// Places the calling pipeline worker on the efficiency cores (`slow`) or back on all of the process's
/// processors ([`worker_cores`]).
fn place_worker(slow: bool) {
    let Some((slow_mask, allowed)) = worker_cores() else { return };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    if set(current_thread(), if slow { slow_mask } else { allowed }) == 0 {
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!("thread placement: the host refused to place a pipeline worker; it stays where it was");
        }
    }
}

/// The processors the title's threads and the layer's frame threads are
/// bound to (the module's text): in [`Mode::Fast`] the host's better cores
/// within the process's processors, where they are fewer than those;
/// otherwise none, and nothing is bound.
fn bound_to() -> Option<usize> {
    static BOUND: OnceLock<Option<usize>> = OnceLock::new();
    *BOUND.get_or_init(|| if mode() == Mode::Fast { chosen() } else { None })
}

/// The logical processors the title's threads and the layer's frame threads
/// run on: those they are bound to ([`bound_to`], the better cores of a
/// hybrid processor with `LEONIDA_CORES=fast`), else every one the host has.
///
/// Adapted from skuza-oss/vodka v0.7.3, GPL-3.0-or-later.
pub fn effective_frame_threads() -> usize {
    bound_to()
        .map(|m| m.count_ones() as usize)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(8, |n| n.get()))
}

/// Whether the title's threads, the ones that make its sound and the layer's all share few processors of one kind: 16
/// logical ones or fewer, with cores of one class. More processors leave the sound's threads room, and a hybrid
/// processor has slower cores that take the background work. Read once; false where the host does not describe its
/// cores.
pub fn few_like_cores() -> bool {
    static FEW: OnceLock<bool> = OnceLock::new();
    *FEW.get_or_init(|| {
        let logical = std::thread::available_parallelism().map_or(0, |n| n.get());
        classed_cores().is_ok_and(|cores| few_alike(logical, &cores))
    })
}

/// [`few_like_cores`] of a host with `logical` processors and these `cores` (class, processors).
fn few_alike(logical: usize, cores: &[(u8, u64)]) -> bool {
    (1..=16).contains(&logical) && !cores.is_empty() && !hybrid(cores)
}

/// The processors a recording thread may run on while it records a phase the frame does not wait for
/// (`LEONIDA_PHASE_CORES`): those it is bound to ([`bound_to`]) and the efficiency cores ([`wide`]). `None` where
/// nothing is bound or there are no such cores.
fn spread_to() -> Option<usize> {
    static TO: OnceLock<Option<usize>> = OnceLock::new();
    *TO.get_or_init(|| {
        let bound = bound_to()? as u64;
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            return None;
        }
        let slow = slower_cores(&classed_cores().ok()?, allowed as u64)?;
        let to = wide(bound, slow, &third_level(u64::MAX));
        match to {
            Some(to) => tracing::info!(
                processors = listed(to),
                "thread placement: a recording thread may run on these while it records a phase that is not one of the \
                 two longest (LEONIDA_PHASE_CORES)"
            ),
            None => tracing::info!("thread placement: no efficiency cores for the recording threads (LEONIDA_PHASE_CORES)"),
        }
        to.map(|to| to as usize)
    })
}

/// `bound` and those of the slower cores `slow` that are under a third-level cache (`caches`: size, processors). The
/// ones under none are low-power cores on another die (Core Ultra): far slower, and of the same class.
fn wide(bound: u64, slow: u64, caches: &[(u64, u64)]) -> Option<u64> {
    let slow = slow & caches.iter().fold(0, |all, cache| all | cache.1) & !bound;
    (slow.count_ones() >= 4).then_some(bound | slow)
}

/// Whether [`spread`] does anything here.
pub fn spreads() -> bool {
    spread_to().is_some()
}

/// Lets the calling thread, one the title's threads' cores are bound for, run on the efficiency cores too (`wide`) or
/// binds it again. Whether the host did.
pub fn spread(wide: bool) -> bool {
    let (Some(to), Some(bound)) = (spread_to(), bound_to()) else { return false };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    set(current_thread(), if wide { to } else { bound }) != 0
}

fn chosen() -> Option<usize> {
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
    let (mut allowed, mut system) = (0usize, 0usize);
    if get(process, &mut allowed, &mut system) == 0 {
        tracing::warn!("thread placement: the host would not say the process's processors; nothing is bound");
        return None;
    }
    let Some(better) = better() else {
        tracing::info!("thread placement: the host does not describe its cores in one group; nothing is bound");
        return None;
    };
    // (Inside what the process was started with.)
    let wanted = better & allowed as u64;
    if wanted == 0 || wanted == allowed as u64 {
        tracing::info!(
            processors = listed(allowed as u64),
            "thread placement: the host's cores are all alike to the process; nothing is bound"
        );
        return None;
    }
    tracing::info!(
        bound = listed(wanted),
        free = listed(allowed as u64),
        "thread placement: the title's threads and the layer's frame threads are bound to the host's better cores \
         as each starts; every other thread (pipeline compiles, the layer's writers, storage and XMA, the host \
         libraries' threads) runs on all of the process's processors"
    );
    Some(wanted as usize)
}

/// `LEONIDA_HYBRID_THREADS` (off unless `1`, read once): what an Intel
/// hybrid processor changes ([`preferred`], [`recording_threads_for`]).
/// Off by default: on an RTX 4070 Laptop with an Intel hybrid processor it
/// cost 25.3 fps against 28.5 without it (1440p DLSS Quality, Series X,
/// 19-20 Dec 2026), the frame then waiting on the card ~5 ms longer.
fn hybrid_threads_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_HYBRID_THREADS"))
}

/// The processor's vendor and model words: CPUID leaf 0's vendor text, and
/// leaf 7's EDX (0 where the processor has no leaf 7).
fn cpuid_words() -> ([u8; 12], u32) {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{__cpuid, __cpuid_count};
        let zero = __cpuid(0);
        let mut vendor = [0u8; 12];
        vendor[..4].copy_from_slice(&zero.ebx.to_le_bytes());
        vendor[4..8].copy_from_slice(&zero.edx.to_le_bytes());
        vendor[8..].copy_from_slice(&zero.ecx.to_le_bytes());
        let seven = if zero.eax >= 7 { __cpuid_count(7, 0).edx } else { 0 };
        (vendor, seven)
    }
    #[cfg(not(target_arch = "x86_64"))]
    ([0; 12], 0)
}

/// Whether CPUID says an Intel hybrid processor (12th generation on): the
/// vendor `GenuineIntel` and leaf 7's EDX bit 15 (`Hybrid`), and the host
/// describes its cores as of more than one class (`cores`).
fn is_intel_hybrid(vendor: &[u8; 12], leaf7_edx: u32, cores: &[(u8, u64)]) -> bool {
    vendor == b"GenuineIntel" && leaf7_edx & 1 << 15 != 0 && !cores.is_empty() && hybrid(cores)
}

/// The host is an Intel hybrid processor ([`is_intel_hybrid`]) and
/// `LEONIDA_HYBRID_THREADS` is on. Read once.
pub fn intel_hybrid() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| {
        if !hybrid_threads_on() {
            return false;
        }
        let (vendor, leaf7) = cpuid_words();
        classed_cores().is_ok_and(|cores| is_intel_hybrid(&vendor, leaf7, &cores))
    })
}

/// The processors of `cores` (class, processors) of a class below the
/// fastest that share no third-level cache (`caches`: size, processors) with
/// the fastest cores: the low-power efficiency cores of a Core Ultra's system
/// die. 0 where there are none.
fn low_power(cores: &[(u8, u64)], caches: &[(u64, u64)]) -> u64 {
    let Some(fastest) = cores.iter().map(|core| core.0).max() else { return 0 };
    let fast = cores.iter().filter(|core| core.0 == fastest).fold(0u64, |all, core| all | core.1);
    let shared = caches.iter().filter(|cache| cache.1 & fast != 0).fold(0u64, |all, cache| all | cache.1);
    cores
        .iter()
        .filter(|core| core.0 < fastest && core.1 & shared == 0)
        .fold(0u64, |all, core| all | core.1)
}

/// The processors to prefer within `allowed` where `low` are the low-power
/// ones: the others, where some are left out and the others still number a
/// console processor each; else `None`, and nothing is preferred.
fn without_low_power(allowed: u64, low: u64) -> Option<u64> {
    let others = allowed & !low;
    (low & allowed != 0 && others.count_ones() >= CONSOLE_PROCESSORS as u32).then_some(others)
}

/// The processors the title's threads and the layer's frame threads are
/// given as a preference (module's text): on an Intel hybrid processor with
/// low-power efficiency cores and `LEONIDA_CORES` unset, all of the
/// process's but those. `None` elsewhere, and nothing changes.
fn preferred() -> Option<u64> {
    static TO: OnceLock<Option<u64>> = OnceLock::new();
    *TO.get_or_init(|| {
        if mode() != Mode::Free
            || std::env::var_os("LEONIDA_CORES").is_some_and(|v| !v.to_string_lossy().trim().is_empty())
            || !intel_hybrid()
        {
            return None;
        }
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            return None;
        }
        let cores = classed_cores().ok()?;
        let low = low_power(&cores, &third_level(u64::MAX));
        let to = without_low_power(allowed as u64, low);
        match to {
            Some(to) => tracing::info!(
                preferred = listed(to),
                low_power = listed(low),
                "thread placement: Intel hybrid processor; the title's threads and the layer's frame threads prefer \
                 all but the low-power efficiency cores (CPU sets, no mask; LEONIDA_HYBRID_THREADS=1)"
            ),
            None => tracing::info!(
                "thread placement: Intel hybrid processor without low-power efficiency cores to leave out; nothing \
                 is bound"
            ),
        }
        // (A host without CPU sets, as some Wine builds: nothing.)
        to.filter(|&to| cpu_sets_of(to).is_some_and(|ids| !ids.is_empty()))
    })
}

/// The host's CPU set ids of the processors of `mask` in group 0
/// (`GetSystemCpuSetInformation`); `None` where the host has no CPU sets.
fn cpu_sets_of(mask: u64) -> Option<Vec<u32>> {
    let get = crate::host::function("kernel32.dll", "GetSystemCpuSetInformation")?;
    // SAFETY: the host exports it with this signature.
    let get: extern "system" fn(*mut u8, u32, *mut u32, *mut c_void, u32) -> i32 = unsafe { std::mem::transmute(get) };
    let mut len = 0u32;
    get(std::ptr::null_mut(), 0, &mut len, std::ptr::null_mut(), 0);
    if len == 0 {
        return None;
    }
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    if get(words.as_mut_ptr().cast(), len, &mut len, std::ptr::null_mut(), 0) == 0 {
        return None;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take(len as usize).collect();
    Some(cpu_set_ids(&bytes, mask))
}

/// Of `SYSTEM_CPU_SET_INFORMATION` entries (size at 0, type at 4; for a CPU
/// set, type 0: its id at 8, its group at 12 and its logical processor's
/// number at 14), the ids of those in group 0 whose processor is in `mask`.
fn cpu_set_ids(bytes: &[u8], mask: u64) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = word(bytes, at, 4) as usize;
        if size < 8 || at + size > bytes.len() {
            break;
        }
        if word(bytes, at + 4, 4) == 0 && size >= 16 {
            let (id, group, processor) = (word(bytes, at + 8, 4) as u32, word(bytes, at + 12, 2), bytes[at + 14]);
            if group == 0 && processor < 64 && mask & 1 << processor != 0 {
                ids.push(id);
            }
        }
        at += size;
    }
    ids
}

/// Gives `thread` [`preferred`]'s processors as its CPU sets, if any.
fn prefer(thread: *mut c_void) {
    let Some(mask) = preferred() else { return };
    static IDS: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    let Some(ids) = IDS.get_or_init(|| cpu_sets_of(mask)) else { return };
    select(thread, ids);
}

/// The processors of `cores` (class, processors) of the fastest class within
/// `allowed`; `None` where all are of one class, or none of them is allowed.
fn fastest_of(cores: &[(u8, u64)], allowed: u64) -> Option<u64> {
    let fastest = cores.iter().map(|core| core.0).max()?;
    if cores.iter().all(|core| core.0 == fastest) {
        return None;
    }
    let fast = cores.iter().filter(|core| core.0 == fastest).fold(0u64, |all, core| all | core.1) & allowed;
    (fast != 0).then_some(fast)
}

/// [`fastest_of`] this processor for this process. Read once.
fn fastest() -> Option<u64> {
    static FASTEST: OnceLock<Option<u64>> = OnceLock::new();
    *FASTEST.get_or_init(|| {
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            return None;
        }
        fastest_of(&classed_cores().ok()?, allowed as u64)
    })
}

/// Whether the calling thread is on one of a hybrid processor's slower cores
/// now; `None` where the processor has one kind of core.
pub fn on_a_slower_core() -> Option<bool> {
    let fast = fastest()?;
    let now = host!("kernel32.dll", "GetCurrentProcessorNumber": extern "system" fn() -> u32)();
    Some(now >= 64 || fast & 1 << now == 0)
}

/// Called first by a thread of the layer's that does alone, once a frame, what
/// one of the title's own threads did, and is waited for: bound as the frame
/// threads are where the title's threads are (`LEONIDA_CORES`); else a hybrid
/// processor's fastest cores as a preference (CPU sets, no mask): woken for a few
/// milliseconds a frame, such a thread may be put on a slower one
/// ([`on_a_slower_core`]).
pub fn short_and_waited_for() {
    if bound_to().is_some() {
        return frame_thread();
    }
    if let Some(ids) = fastest().and_then(cpu_sets_of).filter(|ids| !ids.is_empty()) {
        select(current_thread(), &ids);
    }
}

/// Gives `thread` the CPU sets `ids`, or with none of them its process's again.
fn select(thread: *mut c_void, ids: &[u32]) {
    let Some(set) = crate::host::function("kernel32.dll", "SetThreadSelectedCpuSets") else { return };
    // SAFETY: the host exports it with this signature.
    let set: extern "system" fn(*mut c_void, *const u32, u32) -> i32 = unsafe { std::mem::transmute(set) };
    let list = if ids.is_empty() { std::ptr::null() } else { ids.as_ptr() };
    if set(thread, list, ids.len() as u32) == 0 && BOUND_THREADS[2].fetch_add(1, Relaxed) == 0 {
        tracing::warn!(
            error = %std::io::Error::last_os_error(),
            "thread placement: the host refused a thread's CPU sets; it runs where the host puts it"
        );
    }
}

/// The recording threads an Intel hybrid processor gives room to on its
/// performance cores ([`recording_threads_for`]); `None` elsewhere or with
/// `LEONIDA_HYBRID_THREADS` off (the default). Read once.
pub fn hybrid_recording_threads() -> Option<usize> {
    static N: OnceLock<Option<usize>> = OnceLock::new();
    *N.get_or_init(|| {
        if !intel_hybrid() {
            return None;
        }
        let cores = classed_cores().ok()?;
        let fastest = cores.iter().map(|core| core.0).max()?;
        let fast: Vec<u64> = cores.iter().filter(|core| core.0 == fastest).map(|core| core.1).collect();
        let processors = fast.iter().map(|mask| mask.count_ones() as usize).sum();
        let n = recording_threads_for(fast.len(), processors);
        tracing::info!(
            performance_cores = fast.len(),
            performance_processors = processors,
            recording_threads = n,
            "thread placement: Intel hybrid processor; the recording threads are held to what its performance cores \
             give room for (LEONIDA_HYBRID_THREADS=1)"
        );
        Some(n)
    })
}

/// The recording threads `cores` performance cores of `processors` logical
/// processors give room for beside the title's main and render threads: the
/// title's own five on six cores or fewer, six on seven to nine (eight
/// without hyper-threading: six, render and main), eight on ten or more, or
/// on eight with hyper-threading.
fn recording_threads_for(cores: usize, processors: usize) -> usize {
    match cores {
        0..=6 => 5,
        _ if cores >= 10 || (cores >= 8 && processors >= 16) => 8,
        _ => 6,
    }
}

/// Whose a bound thread is.
#[derive(Clone, Copy)]
enum Side {
    Title,
    Layer,
}

/// Threads bound so far: the title's, the layer's frame threads; and binds
/// the host refused.
static BOUND_THREADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Binds `thread` to [`bound_to`]'s processors, if any; else gives it
/// [`preferred`]'s, if any.
fn bind(thread: *mut c_void, side: Side) {
    let Some(mask) = bound_to() else {
        prefer(thread);
        return;
    };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    if set(thread, mask) == 0 {
        if BOUND_THREADS[2].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "thread placement: the host refused to bind a thread; it runs on all of the process's processors"
            );
        }
        return;
    }
    BOUND_THREADS[side as usize].fetch_add(1, Relaxed);
}

/// Binds the calling thread, one that decodes sound, where the title's threads
/// run (`super::audiothreads`). Whether there is such a place and the host did.
pub(crate) fn bind_audio() -> bool {
    let Some(mask) = bound_to() else { return false };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    set(current_thread(), mask) != 0
}

fn current_thread() -> *mut c_void {
    host!("kernel32.dll", "GetCurrentThread": extern "system" fn() -> *mut c_void)()
}

/// Binds the calling thread, one that runs title code, where the title's
/// threads run (the module's text). Called first by such a thread.
pub fn title_thread() {
    bind(current_thread(), Side::Title);
}

/// [`title_thread`] for a thread of the layer's that does a frame's work
/// (`leonida_gpu::on_frame_thread`).
fn frame_thread() {
    bind(current_thread(), Side::Layer);
}

/// The report's line, when threads were bound since the last one.
#[cfg(feature = "diagnostics")]
fn report() {
    static SAID: Mutex<[u64; 3]> = Mutex::new([0; 3]);
    let now: [u64; 3] = std::array::from_fn(|i| BOUND_THREADS[i].load(Relaxed));
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *said == now {
        return;
    }
    *said = now;
    tracing::debug!(
        "thread placement: bound to the better cores so far: {} title threads, {} of the layer's frame threads; \
         {} binds refused",
        now[0],
        now[1],
        now[2]
    );
}

/// `CREATE_SUSPENDED`.
const CREATE_SUSPENDED: u32 = 4;

fn resume_created_thread(
    thread: *mut c_void,
    flags: u32,
    resume: impl FnOnce(*mut c_void) -> u32,
    close: impl FnOnce(*mut c_void),
) -> bool {
    if flags & CREATE_SUSPENDED != 0 {
        return true;
    }
    if resume(thread) == u32::MAX {
        close(thread);
        false
    } else {
        true
    }
}

/// A title image's new thread, bound where the title's threads run (the
/// module's text) and with nothing known of its id
/// (`super::kernel::forget_thread`) before it runs: created suspended, bound,
/// then let go unless the title asked for it suspended.
pub extern "system" fn CreateThread(
    attributes: *const c_void,
    stack: usize,
    start: *const c_void,
    parameter: *mut c_void,
    flags: u32,
    id: *mut u32,
) -> *mut c_void {
    let create = host!("kernel32.dll", "CreateThread": extern "system" fn(*const c_void, usize, *const c_void, *mut c_void, u32, *mut u32) -> *mut c_void);
    let fresh = super::kernel::fresh_thread_ids();
    if !fresh && bound_to().is_none() && preferred().is_none() {
        return create(attributes, stack, start, parameter, flags, id);
    }
    let mut new = 0;
    let thread = create(attributes, stack, start, parameter, flags | CREATE_SUSPENDED, &mut new);
    if thread.is_null() {
        return thread;
    }
    if fresh {
        super::kernel::forget_thread(new);
    }
    if !id.is_null() {
        // SAFETY: the title's own room for the id.
        unsafe { id.write_unaligned(new) };
    }
    bind(thread, Side::Title);
    if !resume_created_thread(
        thread,
        flags,
        |thread| host!("kernel32.dll", "ResumeThread": extern "system" fn(*mut c_void) -> u32)(thread),
        |thread| {
            host!("kernel32.dll", "CloseHandle": extern "system" fn(*mut c_void) -> i32)(thread);
        },
    ) {
        tracing::warn!("thread placement: ResumeThread failed; closing the suspended title thread");
        return std::ptr::null_mut();
    }
    thread
}

/// A title image's mask for a thread: in [`Mode::Fast`] not passed on (the
/// module's text; the answer is the mask the thread is taken to have, the
/// better cores); in the other modes the host's call as it is.
pub extern "system" fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize {
    static SAID: std::sync::Once = std::sync::Once::new();
    match bound_to() {
        Some(bound) => {
            SAID.call_once(|| {
                tracing::debug!(
                    asked = listed(mask as u64),
                    "thread placement: a title image places a thread with SetThreadAffinityMask; not passed on"
                )
            });
            bound
        }
        None => host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize)(thread, mask),
    }
}

fn host_cores() -> Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    // (efficiency class, the core's processors)
    let found = classed_cores()?;
    // On a host with two kinds of core, the faster kind (the higher class).
    let fastest = found.iter().map(|core| core.0).max().ok_or(NoCores::NotTold)?;
    let mut masks: Vec<u64> = found.iter().filter(|core| core.0 == fastest && core.1 != 0).map(|core| core.1).collect();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if masks.len() < CONSOLE_PROCESSORS {
        return Err(NoCores::Few(masks.len()));
    }
    Ok(std::array::from_fn(|k| masks[k]))
}

/// The processors of `mask` as text: "8-12", "0-7, 13".
fn listed(mask: u64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut n = 0;
    while n < 64 {
        if mask >> n & 1 == 0 {
            n += 1;
            continue;
        }
        let first = n;
        while n < 64 && mask >> n & 1 == 1 {
            n += 1;
        }
        out.push(if n - 1 == first { format!("{first}") } else { format!("{first}-{}", n - 1) });
    }
    out.join(", ")
}

/// What the layer does with a mask the title places a thread with, in
/// [`Mode::Title`].
enum Placed {
    /// A mask of console processors: these host processors.
    Host(u64),
    /// A mask of console processors on a host with no core for each: the
    /// thread is not placed.
    Dropped,
    /// Not console processors (no processor, or one past the console's:
    /// the title's mask of "all", which it makes from the host's own
    /// count): to the host as it is.
    AsItIs,
}

fn placed(mask: u64) -> Placed {
    if mask == 0 || mask >> CONSOLE_PROCESSORS != 0 {
        return Placed::AsItIs;
    }
    match cores() {
        Ok(cores) => Placed::Host(
            (0..CONSOLE_PROCESSORS).filter(|k| mask >> k & 1 == 1).fold(0, |host, k| host | cores[k]),
        ),
        Err(_) => Placed::Dropped,
    }
}

/// Says each mask of console processors the title places threads with once,
/// with what became of it.
fn said(mask: u64, host: Option<u64>, done: bool) {
    static SAID: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.contains(&mask) {
        return;
    }
    said.push(mask);
    match host {
        Some(host) => tracing::debug!(
            console = listed(mask),
            host = listed(host),
            accepted = done,
            "thread placement: the title places a thread on console processors; it runs on the host's"
        ),
        None => tracing::debug!(console = listed(mask), "thread placement: the title places a thread on console processors; not passed on"),
    }
}

/// The title's placement of a thread: not passed on, or translated from the
/// console's processors to the host's, by the mode (the module's text).
pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const GroupAffinity,
    previous: *mut GroupAffinity,
) -> i32 {
    let set = host!("kernel32.dll", "SetThreadGroupAffinity": extern "system" fn(*mut c_void, *const GroupAffinity, *mut GroupAffinity) -> i32);
    if affinity.is_null() {
        return set(thread, affinity, previous);
    }
    // SAFETY: the title passes a `GROUP_AFFINITY`.
    let asked = unsafe { affinity.read_unaligned() };
    let placed = if mode() == Mode::Title { placed(asked.mask as u64) } else { Placed::Dropped };
    match placed {
        Placed::AsItIs => set(thread, affinity, previous),
        Placed::Host(mask) => {
            // (The group as the title has it: it reads the thread's own
            // first, and the cores are all of group 0.)
            let host = GroupAffinity { mask: mask as usize, ..asked };
            let done = set(thread, &host, previous);
            said(asked.mask as u64, Some(mask), done != 0);
            done
        }
        Placed::Dropped => {
            said(asked.mask as u64, None, true);
            if previous.is_null() {
                return 1;
            }
            // What the thread has, as the call would have told it.
            let get = host!("kernel32.dll", "GetThreadGroupAffinity": extern "system" fn(*mut c_void, *mut GroupAffinity) -> i32);
            get(thread, previous)
        }
    }
}

/// Whether the title's calls that turn the host's wake boost off are answered
/// and not passed on (`LEONIDA_PRIORITY_BOOST`, read once; on unless it is
/// `0`). The title turns the boost off for its whole process at its start, the
/// layer's threads with it: a thread woken from a wait (a fence, an event)
/// then waits for its turn at its base priority, where any other Windows
/// program's runs at once. On a processor that other programs kept busy the
/// frame rate was then some 70 % of what it is with the boost (one PC;
/// figures: `docs/environment-variables.md`). A call that asks the boost on is
/// always passed on.
///
/// For the whole process, not for a list of its threads: the threads wait for
/// each other's locks, and one that holds a lock and has no boost would be
/// passed by those that wait for it. No boost takes a thread past the sound's
/// mixer, which is time critical: at the top of the class already.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn boost_kept() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| boost_kept_from(std::env::var_os(BOOST).as_deref()))
}

const BOOST: &str = "LEONIDA_PRIORITY_BOOST";

/// [`boost_kept`] for the variable's value: on where it is not given or empty.
fn boost_kept_from(value: Option<&std::ffi::OsStr>) -> bool {
    let given = value.filter(|v| !v.to_string_lossy().trim().is_empty());
    given.is_none_or(|v| leonida_core::switch::value_on(BOOST, Some(v)))
}

/// A title call that asks the wake boost of `what` off (`disable`) or on, with
/// the switch at `kept`: an ask to turn it off is answered as done while it is
/// kept, any other goes to the host by `pass`. The first few calls are said.
fn boost_call(what: &str, disable: i32, kept: bool, pass: impl FnOnce() -> i32) -> i32 {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let answered = disable != 0 && kept;
    if CALLS.fetch_add(1, Relaxed) < 4 {
        tracing::info!(
            what,
            disable,
            answered,
            "thread placement: the title's ask about the wake boost (LEONIDA_PRIORITY_BOOST=0 passes it on)"
        );
    }
    if answered { 1 } else { pass() }
}

/// The title's `SetProcessPriorityBoost` ([`boost_kept`]).
pub extern "system" fn SetProcessPriorityBoost(process: *mut c_void, disable: i32) -> i32 {
    boost_call("process", disable, boost_kept(), || {
        host!("kernel32.dll", "SetProcessPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(process, disable)
    })
}

/// The title's `SetThreadPriorityBoost` ([`boost_kept`]).
pub extern "system" fn SetThreadPriorityBoost(thread: *mut c_void, disable: i32) -> i32 {
    boost_call("thread", disable, boost_kept(), || {
        host!("kernel32.dll", "SetThreadPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(thread, disable)
    })
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "placement",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-processthreads-*",
        ],
        exports: vec![
            hle_export!(SetThreadGroupAffinity),
            hle_export!(SetThreadAffinityMask),
            hle_export!(CreateThread),
            hle_export!(SetProcessPriorityBoost),
            hle_export!(SetThreadPriorityBoost),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONSOLE_PROCESSORS, CREATE_SUSPENDED, Mode, cpu_set_ids, ecores_on, hybrid, is_intel_hybrid, largest_cache_mask,
        low_power, parse_mode, recording_threads_for, resume_created_thread, slower_cores, wide, without_low_power,
    };
    use std::ffi::c_void;
    use std::ffi::OsStr;

    /// The fastest class of a hybrid processor, within what the process has;
    /// nothing on one whose cores are alike.
    #[test]
    fn the_fastest_cores_are_told_only_where_there_are_slower_ones() {
        use super::fastest_of;
        // Core Ultra 7 155H: performance cores 0-1 and 10-19 (class 2), the
        // others of class 1.
        let pairs = [0b11u64].into_iter().chain((0..5).map(|i| 0b11u64 << (10 + 2 * i))).map(|mask| (2u8, mask));
        let ones = (2..10).chain(20..22).map(|i| (1u8, 1u64 << i));
        let ultra: Vec<_> = pairs.chain(ones).collect();
        assert_eq!(fastest_of(&ultra, u64::MAX), Some(0xF_FC03));
        assert_eq!(fastest_of(&ultra, 0xFFF), Some(0xC03), "within the process's");
        assert_eq!(fastest_of(&ultra, 0x3FC), None, "none of them the process's");
        assert_eq!(fastest_of(&[(0, 0b11), (0, 0b1100)], u64::MAX), None);
        assert_eq!(fastest_of(&[], u64::MAX), None);
    }

    /// The storage workers' cores: a Core Ultra 7 155H's eight efficiency cores, not the two of its system die, which
    /// are of the same class under no cache of the others'.
    #[test]
    fn the_storage_workers_cores_are_the_efficiency_cores_beside_the_fast_ones() {
        use super::beside;
        let pairs = [0b11u64].into_iter().chain((0..5).map(|i| 0b11u64 << (10 + 2 * i))).map(|mask| (2u8, mask));
        let ones = (2..10).chain(20..22).map(|i| (1u8, 1u64 << i));
        let ultra: Vec<_> = pairs.chain(ones).collect();
        let cache = [(24 << 20, 0xF_FFFFu64)];
        assert_eq!(beside(&ultra, &cache, u64::MAX), Some(0x3FC));
        assert_eq!(beside(&ultra, &cache, 0xF_FC3F), Some(0x3C), "within the process's");
        assert_eq!(beside(&ultra, &cache, 0xF_FC1F), None, "three of them");
        assert_eq!(beside(&[(0, 0b11), (0, 0b1100)], &cache, u64::MAX), None, "cores all alike");
    }

    /// On this processor, where it has such cores: a worker is given their CPU sets and runs on one of them, and has
    /// none of its own after.
    #[test]
    fn a_storage_worker_runs_on_the_efficiency_cores_and_on_any_again() {
        use super::{current_thread, has_storage_cores, on_a_slower_core, storage_sets, storage_worker};
        if !has_storage_cores() {
            return;
        }
        let get = crate::host::function("kernel32.dll", "GetThreadSelectedCpuSets").expect("a host with CPU sets");
        // SAFETY: the host exports it with this signature.
        let get: extern "system" fn(*mut c_void, *mut u32, u32, *mut u32) -> i32 = unsafe { std::mem::transmute(get) };
        let own = move || {
            let (mut sets, mut n) = ([0u32; 64], 0u32);
            assert_ne!(get(current_thread(), sets.as_mut_ptr(), 64, &mut n), 0);
            sets[..n as usize].to_vec()
        };
        std::thread::spawn(move || {
            assert!(own().is_empty());
            storage_worker(true);
            assert_eq!(own(), storage_sets().unwrap());
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert_eq!(on_a_slower_core(), Some(true));
            storage_worker(false);
            assert!(own().is_empty());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn few_like_cores_are_sixteen_processors_of_one_class_at_most() {
        use super::few_alike;
        let of = |cores: usize, class: u8| vec![(class, 0b11u64); cores];
        // 6 and 8 cores with two threads each, 8 without.
        assert!(few_alike(12, &of(6, 0)) && few_alike(16, &of(8, 0)) && few_alike(8, &of(8, 0)));
        assert!(!few_alike(24, &of(12, 0)) && !few_alike(32, &of(16, 0)));
        // 6 fast cores and 4 slower ones: 16 processors of two kinds.
        let mixed: Vec<_> = of(6, 1).into_iter().chain(of(4, 0)).collect();
        assert!(!few_alike(16, &mixed));
        assert!(!few_alike(0, &of(8, 0)) && !few_alike(8, &[]));
    }

    /// The wake boost is kept unless the player says not to.
    #[test]
    fn the_wake_boost_is_kept_unless_the_player_says_not_to() {
        use super::boost_kept_from;
        let kept = |value: &str| boost_kept_from(Some(std::ffi::OsStr::new(value)));
        assert!(boost_kept_from(None) && kept("") && kept(" "), "not given: kept");
        assert!(kept("1") && kept("on"));
        assert!(["0", "0 ", "off", "false", "no"].iter().all(|value| !kept(value)));
    }

    /// An ask to turn the boost off is answered as done and the host is not asked; one that turns it on always
    /// reaches the host, and with the switch at 0 both do. What the host answers is the title's answer.
    #[test]
    fn only_an_ask_to_turn_the_boost_off_stays_here() {
        let asked = |disable, kept| {
            let mut passed = false;
            let answer = super::boost_call("test", disable, kept, || {
                passed = true;
                7
            });
            (answer, passed)
        };
        assert_eq!(asked(1, true), (1, false), "answered, not passed on");
        assert_eq!(asked(0, true), (7, true), "an ask to turn it on goes through");
        assert_eq!([asked(1, false), asked(0, false)], [(7, true); 2], "the switch at 0: all go through");
    }

    /// One at a time for the two tests below: with the switch at 0 the first turns the whole process's boost off.
    fn boosts() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The title's own call, for its process, by what Windows then says of the process.
    #[test]
    fn the_processs_boost_stays_on_through_the_titles_ask() {
        use super::{SetProcessPriorityBoost, boost_kept, host};
        let _one = boosts();
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessPriorityBoost": extern "system" fn(*mut c_void, *mut i32) -> i32);
        let is_off = || {
            let mut off = -1;
            assert_ne!(get(process, &mut off), 0);
            off != 0
        };
        assert!(!is_off(), "a new process has it");
        assert_eq!(SetProcessPriorityBoost(process, 1), 1);
        assert_eq!(is_off(), !boost_kept());
        assert_ne!(SetProcessPriorityBoost(process, 0), 0);
        assert!(!is_off());
    }

    /// The same on a thread of its own, by what Windows then says of it.
    #[test]
    fn a_threads_boost_stays_on_through_the_titles_ask() {
        use super::{SetThreadPriorityBoost, boost_call, boost_kept, current_thread, host};
        let _one = boosts();
        std::thread::spawn(|| {
            let set = host!("kernel32.dll", "SetThreadPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32);
            let get = host!("kernel32.dll", "GetThreadPriorityBoost": extern "system" fn(*mut c_void, *mut i32) -> i32);
            let is_off = || {
                let mut off = -1;
                assert_ne!(get(current_thread(), &mut off), 0);
                off != 0
            };
            let ask = |disable, kept| boost_call("test", disable, kept, || set(current_thread(), disable));
            assert!(!is_off(), "a new thread has it");
            assert_eq!((ask(1, true), is_off()), (1, false));
            assert_ne!(ask(1, false), 0);
            assert!(is_off());
            assert_ne!(ask(0, true), 0);
            assert!(!is_off());
            // The title's own call, by the switch as this process has it.
            assert_ne!(SetThreadPriorityBoost(current_thread(), 1), 0);
            assert_eq!(is_off(), !boost_kept());
        })
        .join()
        .unwrap();
    }

    /// Only `GenuineIntel` with CPUID's hybrid bit and cores of two classes
    /// or more: an AMD processor, or an Intel one of one kind, changes nothing.
    #[test]
    fn only_an_intel_hybrid_processor_is_one() {
        let two: Vec<(u8, u64)> = vec![(1, 0b11), (0, 0b100)];
        let one: Vec<(u8, u64)> = vec![(0, 0b11), (0, 0b1100)];
        assert!(is_intel_hybrid(b"GenuineIntel", 1 << 15, &two));
        assert!(!is_intel_hybrid(b"GenuineIntel", 0, &two), "no hybrid bit");
        assert!(!is_intel_hybrid(b"GenuineIntel", 1 << 15, &one), "one class");
        assert!(!is_intel_hybrid(b"GenuineIntel", 1 << 15, &[]));
        assert!(!is_intel_hybrid(b"AuthenticAMD", 1 << 15, &two), "AMD");
        assert!(!is_intel_hybrid(b"AuthenticAMD", 0, &one));
    }

    /// Core Ultra 7 155H: the low-power efficiency cores are those under no
    /// third-level cache with the performance cores; a Raptor Lake's
    /// efficiency cores share it, and an AMD processor has none.
    #[test]
    fn low_power_cores_are_the_slower_ones_away_from_the_performance_cores_cache() {
        // Performance cores 0-1 and 10-19 (class 2), efficiency 2-9 (class 1), low-power 20-21 (class 1).
        let mut ultra: Vec<(u8, u64)> = vec![(2, 0b11)];
        ultra.extend((0..5).map(|c| (2u8, 0b11u64 << (10 + 2 * c))));
        ultra.extend((2..10).map(|p| (1u8, 1u64 << p)));
        ultra.extend([(1u8, 1u64 << 20), (1u8, 1u64 << 21)]);
        let caches = [(24u64 << 20, 0xF_FFFF)];
        assert_eq!(low_power(&ultra, &caches), 0x30_0000);
        // 22 processors, 20 left: preferred.
        assert_eq!(without_low_power(0x3F_FFFF, 0x30_0000), Some(0xF_FFFF));
        // Too few left for the console's processors, or none to leave: nothing.
        assert_eq!(without_low_power(0x3_FFFF & !0xF, 0x3_0000), None);
        assert_eq!(without_low_power(0xF_FFFF, 0x30_0000), None, "not among the process's");
        assert_eq!(without_low_power(0xF_FFFF, 0), None);
        // Raptor Lake 14700K: efficiency cores under the shared cache: none.
        let mut raptor: Vec<(u8, u64)> = (0..8).map(|c| (1u8, 0b11u64 << (2 * c))).collect();
        raptor.extend((16..28).map(|p| (0u8, 1u64 << p)));
        assert_eq!(low_power(&raptor, &[(33 << 20, 0xFFF_FFFF)]), 0);
        // One class (AMD): none.
        let uniform: Vec<(u8, u64)> = (0..8).map(|c| (0u8, 0b11u64 << (2 * c))).collect();
        assert_eq!(low_power(&uniform, &[(32 << 20, 0xFFFF)]), 0);
        assert_eq!(low_power(&[], &[]), 0);
    }

    /// The recording threads by performance cores: the title's five at six
    /// or fewer, six at eight without hyper-threading, eight with it or at
    /// ten or more.
    #[test]
    fn recording_threads_fit_the_performance_cores() {
        assert_eq!(recording_threads_for(4, 8), 5);
        assert_eq!(recording_threads_for(6, 12), 5);
        assert_eq!(recording_threads_for(8, 8), 6);
        assert_eq!(recording_threads_for(8, 16), 8);
        assert_eq!(recording_threads_for(7, 14), 6);
        assert_eq!(recording_threads_for(10, 10), 8);
    }

    /// CPU set entries of 32 bytes: the ids of group 0's processors of the
    /// mask, others and other types left out, a short entry ending the walk.
    #[test]
    fn cpu_set_ids_are_read_by_processor() {
        let entry = |kind: u32, id: u32, group: u16, processor: u8| {
            let mut e = vec![0u8; 32];
            e[..4].copy_from_slice(&32u32.to_le_bytes());
            e[4..8].copy_from_slice(&kind.to_le_bytes());
            e[8..12].copy_from_slice(&id.to_le_bytes());
            e[12..14].copy_from_slice(&group.to_le_bytes());
            e[14] = processor;
            e
        };
        let mut bytes = Vec::new();
        for p in 0..6u8 {
            bytes.extend(entry(0, 0x100 + u32::from(p), 0, p));
        }
        bytes.extend(entry(0, 0x200, 1, 2));
        bytes.extend(entry(1, 0x300, 0, 3));
        assert_eq!(cpu_set_ids(&bytes, 0b10_1101), vec![0x100, 0x102, 0x103, 0x105]);
        bytes.extend([4, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cpu_set_ids(&bytes, u64::MAX).len(), 6);
    }

    #[test]
    fn a_recording_thread_goes_wide_onto_the_efficiency_cores_under_a_third_level_cache() {
        // Core Ultra 7 155H: performance cores 0-1 and 10-19, efficiency cores 2-9, low-power ones 20-21 under no L3.
        let (bound, slow) = (0xF_FC03, 0x30_03FC);
        assert_eq!(wide(bound, slow, &[(24 << 20, 0xF_FFFF)]), Some(0xF_FFFF));
        // None but low-power ones, or too few.
        assert_eq!(wide(0xFF, 0xF00, &[(12 << 20, 0xFF)]), None);
        assert_eq!(wide(0xFFF, 0x7000, &[(12 << 20, 0x7FFF)]), None);
        assert_eq!(wide(bound, slow, &[]), None);
    }

    /// The pipeline workers' efficiency cores: those of a lower class on a hybrid processor with 4 or more of
    /// each kind; none on a processor of one kind of core (an X3D's), nor with too few of either.
    #[test]
    fn efficiency_cores_are_only_a_hybrid_processors_slower_class() {
        // 6 performance cores of 2 processors (class 1), 8 efficiency cores of 1 (class 0): 20 processors.
        let mut hybrid: Vec<(u8, u64)> = (0..6).map(|c| (1u8, 0b11u64 << (2 * c))).collect();
        hybrid.extend((0..8).map(|c| (0u8, 1u64 << (12 + c))));
        assert_eq!(slower_cores(&hybrid, 0xf_ffff), Some(0xf_f000));
        // Inside the process's processors only; too few of either kind there: none.
        assert_eq!(slower_cores(&hybrid, 0x0_ffff), Some(0x0_f000));
        assert_eq!(slower_cores(&hybrid, 0x0_7fff), None, "3 efficiency processors");
        assert_eq!(slower_cores(&hybrid, 0xf_f007), None, "3 performance processors");
        // Three classes (performance, efficiency, low-power efficiency on the system die): the efficiency cores
        // only, not the low-power ones.
        let mut three = hybrid.clone();
        for core in three.iter_mut() {
            core.0 += 1;
        }
        three.push((0u8, 1u64 << 20));
        three.push((0u8, 1u64 << 21));
        assert_eq!(slower_cores(&three, 0x3f_ffff), Some(0x0f_f000));
        // One class (an X3D's two dies, a uniform processor): nothing changes.
        let uniform: Vec<(u8, u64)> = (0..16).map(|c| (0u8, 0b11u64 << (2 * c))).collect();
        assert_eq!(slower_cores(&uniform, u64::MAX), None);
        assert_eq!(slower_cores(&[], u64::MAX), None);
        assert!(ecores_on(None));
        assert!(ecores_on(Some("1")));
        assert!(!ecores_on(Some("0")));
        assert!(!ecores_on(Some(" OFF ")));
        assert!(!ecores_on(Some("false")));
    }

    #[test]
    fn cores_mode_reads_each_word_whatever_its_case() {
        let mode = |v: &str| parse_mode(Some(OsStr::new(v)), || unreachable!("asked: {v}"));
        assert_eq!(mode("fast"), Mode::Fast);
        assert_eq!(mode("title"), Mode::Title);
        assert_eq!(mode("free"), Mode::Free);
        assert_eq!(mode("FREE"), Mode::Free);
        assert_eq!(mode(" Title\r"), Mode::Title);
    }

    #[test]
    fn cores_mode_goes_by_the_processor_when_unset_or_not_a_word_of_it() {
        for value in [None, Some(""), Some(" "), Some("fre"), Some("freely"), Some("1")] {
            let value = value.map(OsStr::new);
            assert_eq!(parse_mode(value, || true), Mode::Free, "hybrid: {value:?}");
            assert_eq!(parse_mode(value, || false), Mode::Fast, "one kind of core: {value:?}");
        }
        assert!(hybrid(&[(1, 0b11), (1, 0b1100), (0, 0b1_0000)]));
        assert!(!hybrid(&[(0, 0b11), (0, 0b1100)]));
        assert!(!hybrid(&[]));
    }

    #[test]
    fn failed_resume_closes_the_new_thread() {
        let thread = std::ptr::NonNull::<c_void>::dangling().as_ptr();
        let mut closed = std::ptr::null_mut();
        assert!(!resume_created_thread(
            thread,
            0,
            |_| u32::MAX,
            |handle| closed = handle,
        ));
        assert_eq!(closed, thread);
    }

    #[test]
    fn caller_suspended_threads_are_not_resumed_or_closed() {
        let thread = std::ptr::NonNull::<c_void>::dangling().as_ptr();
        assert!(resume_created_thread(
            thread,
            CREATE_SUSPENDED,
            |_| panic!("a caller-suspended thread must stay suspended"),
            |_| panic!("a caller-suspended thread must stay open"),
        ));
    }

    #[test]
    fn symmetric_l3_domains_choose_one_console_sized_domain() {
        let first = 0xffff;
        let second = 0xffff_0000;
        assert_eq!(
            largest_cache_mask(&[(32, second), (32, first)], first | second),
            first
        );
    }

    #[test]
    fn symmetric_l3_domains_smaller_than_console_keep_the_union() {
        let first = 0x0fff;
        let second = 0x0fff_0000;
        assert_eq!(
            largest_cache_mask(&[(32, first), (32, second)], first | second),
            first | second
        );
    }

    #[test]
    fn symmetric_l3_tie_uses_the_exact_console_processor_threshold() {
        let fourteen = (1u64 << CONSOLE_PROCESSORS) - 1;
        let second_fourteen = fourteen << 16;
        assert_eq!(
            largest_cache_mask(
                &[(32, second_fourteen), (32, fourteen)],
                fourteen | second_fourteen
            ),
            fourteen
        );

        let thirteen = (1u64 << (CONSOLE_PROCESSORS - 1)) - 1;
        let second_thirteen = thirteen << 16;
        assert_eq!(
            largest_cache_mask(
                &[(32, second_thirteen), (32, thirteen)],
                thirteen | second_thirteen
            ),
            thirteen | second_thirteen
        );
    }

    #[test]
    fn unequal_l3_sizes_keep_the_largest_domain() {
        let first = 0xffff;
        let second = 0xffff_0000;
        assert_eq!(
            largest_cache_mask(&[(32, first), (96, second)], first | second),
            second
        );
    }

    #[test]
    fn a_single_largest_l3_domain_keeps_existing_selection() {
        let larger_cache = 0x0fff;
        let smaller_cache = 0xffff_0000;
        assert_eq!(
            largest_cache_mask(
                &[(96, larger_cache), (32, smaller_cache)],
                larger_cache | smaller_cache
            ),
            larger_cache
        );
    }

    #[test]
    fn selected_l3_mask_is_limited_to_the_fastest_class() {
        let first = 0xffff;
        let fastest = 0x00ff;
        assert_eq!(largest_cache_mask(&[(96, first)], fastest), fastest);
    }

    #[test]
    fn no_l3_cache_data_returns_an_empty_mask() {
        assert_eq!(largest_cache_mask(&[], u64::MAX), 0);
    }
}
