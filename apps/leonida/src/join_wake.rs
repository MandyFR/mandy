//! `LEONIDA_JOIN_WAKE` (`1`, the default; `count`; `0`: off): the title's main thread, as it starts to wait for the
//! jobs of a frame, looks at whether jobs are queued while workers nobody has woken sleep.
//!
//! The title's job workers sleep one by one, each on its own event, with a word beside it that says
//! whether it was woken. Who queues a job wakes as many as the queue then needs, but a worker that
//! goes to sleep at that moment, or a job queued by a worker that goes on with another one, can
//! leave a job in the queue and a sleeper beside it until the next wake. Where the main thread
//! waits for those very jobs, the frame waits too.
//!
//! - `count`: nothing in the title changes. Every 30 s, one line says how often the main thread
//!   waited, how long, and in how many of the waits a job was queued beside a sleeper at the start:
//!   the time of those is the most that waking them can give.
//! - `1`: the same, and the title's own function that wakes workers is called for those jobs, as the
//!   title calls it after queueing. A worker woken for nothing finds the queue empty and sleeps again.
//!
//! Two waits, on the main thread alone (known by the return address of the one wait it makes for the
//! world's update, once a frame): the wait for a graph of tasks, and the wait for a descriptor
//! another thread is making. Only in the build whose code is compared here, and all of it or nothing.
//!
//! With more jobs than the first pool has workers, the rest is asked of the pool it is linked to, as
//! the title's own workers take jobs from there ([`plan`]).
//!
//! `LEONIDA_MAIN_PRIORITY` (off; `1`, or `2`): the main thread, once known, runs that many steps
//! above normal. Alone or with the above.
//!
//! Adapted from another port (`docs/credits.md`). Written here: the count per wait with its time and
//! the line per frame.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use leonida_loader::callhook::{self, Regs};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

// ---- the title's code, by offset in the image ----

/// The wait for a graph of tasks (`graph` in rcx): `push rsi; sub rsp, 20h`.
const WAIT: usize = 0x0509_8940;
const WAIT_BYTES: [u8; 5] = [0x56, 0x48, 0x83, 0xEC, 0x20];
/// Its last step, the graph's count set to 0, then a jump back to its return.
const WAIT_END: usize = 0x0509_8990;
const WAIT_END_BYTES: [u8; 7] = [0xC7, 0x41, 0x48, 0x00, 0x00, 0x00, 0x00];
const WAIT_END_AFTER: [u8; 2] = [0xEB, 0xB3];
/// Where the main thread's wait for the world's update returns to.
const WORLD_WAIT_RETURN: usize = 0x0067_B779;
/// `wake(pool, n)`: wakes sleepers until `n` workers of the pool are awake. Whole.
const WAKE: usize = 0x04DA_4240;
const WAKE_BYTES: [u8; 150] = [
    0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0x71, 0x14, 0x48, 0x85, 0xF6, //
    0x74, 0x79, 0x48, 0x8B, 0x01, 0x39, 0xF2, 0x49, 0x89, 0xF0, 0x0F, 0x4D, 0xD6, 0x49, 0xC1, 0xE0, //
    0x06, 0x45, 0x31, 0xC9, 0x66, 0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, //
    0x46, 0x8B, 0x54, 0x08, 0x10, 0x49, 0x83, 0xC1, 0x40, 0x44, 0x29, 0xD2, 0x4D, 0x39, 0xC8, 0x75, //
    0xEF, 0x85, 0xD2, 0x7E, 0x46, 0xBF, 0x01, 0x00, 0x00, 0x00, 0xBB, 0x10, 0x00, 0x00, 0x00, 0x48, //
    0x8B, 0x01, 0x44, 0x8B, 0x04, 0x18, 0x45, 0x85, 0xC0, 0x75, 0x20, 0xC7, 0x04, 0x18, 0x01, 0x00, //
    0x00, 0x00, 0xFF, 0xCA, 0x49, 0x89, 0xCE, 0x48, 0x8B, 0x44, 0x18, 0x08, 0x89, 0xD5, 0x48, 0x89, //
    0xC1, 0xE8, 0x7A, 0x16, 0x26, 0xFB, 0x4C, 0x89, 0xF1, 0x89, 0xEA, 0x48, 0x39, 0xF7, 0x73, 0x0B, //
    0x48, 0xFF, 0xC7, 0x48, 0x83, 0xC3, 0x40, 0x85, 0xD2, 0x7F, 0xC4, 0x48, 0x83, 0xC4, 0x20, 0x5B, //
    0x5D, 0x5F, 0x5E, 0x41, 0x5E, 0xC3,
];
/// What makes a pool, with the address of the pools and their stride in it.
const MAKE_POOL: usize = 0x0582_CAB0;
const MAKE_POOL_BYTES: [u8; 21] = [
    0x89, 0xC8, 0x49, 0x89, 0xD0, 0x89, 0xCA, 0x48, 0x8D, 0x0D, 0x42, 0x32, 0x99, 0x01, 0x48, 0xC1, 0xE0, 0x06, 0x48, //
    0x01, 0xC1,
];
/// What takes a job from a pool, with the levels' stride in it.
const TAKE_JOB: usize = 0x04D9_D9F0;
const TAKE_JOB_BYTES: [u8; 33] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x63, 0x79, 0x18, 0x48, 0x85, 0xFF, 0x78, 0x44, 0x48, 0x69, 0xDF, //
    0x08, 0x60, 0x00, 0x00, 0x48, 0x89, 0xCE, 0x48, 0xFF, 0xC7, 0x48, 0x8B, 0x4E, 0x08,
];
/// Whether a level is empty: its two counts compared.
const LEVEL_EMPTY: usize = 0x04D9_DA50;
const LEVEL_EMPTY_BYTES: [u8; 11] = [0x8B, 0x01, 0x8B, 0x49, 0x04, 0x39, 0xC8, 0x0F, 0x94, 0xC0, 0xC3];
/// The call by which a thread waits for a descriptor, and the function it calls.
const DESCRIPTOR_WAIT: usize = 0x005D_F640;
const DESCRIPTOR_WAIT_BYTES: [u8; 5] = [0xE8, 0x8B, 0x8E, 0xB9, 0xFF];
const EVENT_WAIT: usize = 0x0017_84D0;
const EVENT_WAIT_BYTES: [u8; 12] = [0xBA, 0xFF, 0xFF, 0xFF, 0xFF, 0x48, 0xFF, 0x25, 0x44, 0xB6, 0x61, 0x06];

/// The pools, side by side; the first two are those the frame's jobs go to.
const POOLS: usize = 0x071B_FD00;
const POOL_COUNT: usize = 4;
/// In a pool, the pool its workers also take jobs for, or 0.
const POOL_LINK: usize = 0x28;
const POOL_STRIDE: usize = 0x40;
const WORKER_STRIDE: usize = 0x40;
const WORKER_AWAKE: usize = 0x10;
const LEVEL_STRIDE: usize = 0x6008;
/// What a level holds at most.
const LEVEL_ROOM: u32 = 2048;

// ---- the switch ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    Wake,
}

/// `LEONIDA_JOIN_WAKE`'s value; `None` for one that is no value of it.
fn parse(value: Option<&str>) -> Option<Mode> {
    Some(match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => Mode::Off,
        Some("count") => Mode::Count,
        None | Some("" | "1" | "on" | "true" | "yes") => Mode::Wake,
        Some(_) => return None,
    })
}

/// `LEONIDA_MAIN_PRIORITY`'s value: the steps above normal, 1 or 2; 0: as the title leaves it.
fn parse_priority(value: Option<&str>) -> Option<i32> {
    Some(match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "0" | "off" | "false" | "no") => 0,
        Some("1" | "on" | "true" | "yes") => 1,
        Some("2") => 2,
        Some(_) => return None,
    })
}

// ---- a pool ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pool {
    workers: u32,
    awake: u32,
    queued: u32,
}

impl Pool {
    /// How many workers awake the title asks for with these jobs queued.
    fn wanted(self) -> u32 {
        self.awake.saturating_add(self.queued).min(self.workers)
    }

    /// The sleepers a queued job has nobody on the way for.
    fn forgotten(self) -> u32 {
        self.wanted() - self.awake.min(self.wanted())
    }
}

/// The pool at `at`, the `index`th; `None` before the title made it, or if it does not read as one.
///
/// # Safety
/// `at` is a pool of the title's (0x40 bytes), zeroed before it is made; its arrays are never freed.
unsafe fn pool(at: usize, index: usize) -> Option<Pool> {
    // SAFETY: as this function's contract; every word read is one the title's threads write whole.
    unsafe {
        let word = |at: usize| (*(at as *const AtomicU32)).load(Relaxed);
        let workers_at = (*(at as *const AtomicUsize)).load(Relaxed);
        let levels_at = (*((at + 0x08) as *const AtomicUsize)).load(Relaxed);
        let (own, workers, top) = (word(at + 0x10), word(at + 0x14), word(at + 0x18));
        if workers_at == 0 || levels_at == 0 || own as usize != index || !(1..=64).contains(&workers) || top >= 16 {
            return None;
        }
        let awake = (0..workers as usize).map(|w| word(workers_at + w * WORKER_STRIDE + WORKER_AWAKE).min(1)).sum();
        let queued = (0..=top as usize)
            .map(|l| levels_at + l * LEVEL_STRIDE)
            // Two reads of words other threads move on: a difference that cannot be is one read across a change.
            .map(|l| word(l).wrapping_sub(word(l + 4)))
            .filter(|&n| n <= LEVEL_ROOM)
            .sum();
        Some(Pool { workers, awake, queued })
    }
}

/// What to ask the title's wake for, as (pool, workers awake in all): the first two pools each for
/// its own jobs, and `linked` (the number and state of the pool the first is linked to) for the jobs
/// the first has no worker left for.
fn plan(pools: [Option<Pool>; 2], linked: Option<(usize, Pool)>) -> [Option<(usize, u32)>; 3] {
    let mut plan = [None; 3];
    for (index, pool) in pools.into_iter().enumerate() {
        plan[index] = pool.filter(|p| p.forgotten() > 0).map(|p| (index, p.wanted()));
    }
    let Some(first) = pools[0] else { return plan };
    let rest = first.awake.saturating_add(first.queued).saturating_sub(first.workers);
    if let Some((index, pool)) = linked.filter(|&(index, _)| index != 0 && rest > 0) {
        let wanted = pool.awake.saturating_add(rest).min(pool.workers);
        if wanted > pool.awake {
            match &mut plan[1] {
                Some((_, own)) if index == 1 => *own = wanted.max(*own),
                _ => plan[2] = Some((index, wanted)),
            }
        }
    }
    plan
}

// ---- what is counted ----

/// One kind of wait: how many, their time, and the same of those that began with a job forgotten.
#[derive(Default)]
struct Waits {
    all: AtomicU64,
    all_ns: AtomicU64,
    forgot: AtomicU64,
    forgot_ns: AtomicU64,
    sleepers: AtomicU64,
}

impl Waits {
    fn add(&self, ns: u64, sleepers: u32) {
        self.all.fetch_add(1, Relaxed);
        self.all_ns.fetch_add(ns, Relaxed);
        if sleepers > 0 {
            self.forgot.fetch_add(1, Relaxed);
            self.forgot_ns.fetch_add(ns, Relaxed);
            self.sleepers.fetch_add(u64::from(sleepers), Relaxed);
        }
    }

    /// What was added since the last call, as text, over `frames` frames.
    fn take(&self, frames: f64) -> String {
        let [all, ns, forgot, forgot_ns, sleepers] =
            [&self.all, &self.all_ns, &self.forgot, &self.forgot_ns, &self.sleepers].map(|n| n.swap(0, Relaxed) as f64);
        format!(
            "{:.2} waits of {:.3} ms in all, {:.2} of them ({:.3} ms) begun with a job queued beside a sleeper nobody had \
             woken ({:.1} such sleepers each)",
            all / frames,
            ns / frames / 1e6,
            forgot / frames,
            forgot_ns / frames / 1e6,
            sleepers / forgot.max(1.0),
        )
    }
}

struct Placed {
    base: usize,
    mode: Mode,
    /// Steps above normal for the main thread, or 0.
    priority: i32,
    /// The main thread's id, 0 until its first wait for the world.
    main: AtomicU32,
    /// Waits for the world: one a frame.
    frames: AtomicU64,
    tasks: Waits,
    descriptors: Waits,
    unread: AtomicU64,
    /// Calls of the title's wake.
    calls: AtomicU64,
}

static PLACED: OnceLock<Placed> = OnceLock::new();

thread_local! {
    /// The wait for tasks this thread is in: the graph, its start, the sleepers forgotten.
    static OPEN: Cell<Option<(u64, Instant, u32)>> = const { Cell::new(None) };
}

fn thread_id() -> u32 {
    // SAFETY: no requirement.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

impl Placed {
    fn pool(&self, index: usize) -> Option<Pool> {
        // SAFETY: the title's pools, found through the code compared in `install`.
        unsafe { pool(self.base + POOLS + index * POOL_STRIDE, index) }
    }

    /// The pool the first one is linked to.
    fn linked(&self) -> Option<(usize, Pool)> {
        // SAFETY: as in `pool`; a word the title writes whole.
        let link = unsafe { (*((self.base + POOLS + POOL_LINK) as *const AtomicUsize)).load(Relaxed) };
        let index = (1..POOL_COUNT).find(|i| self.base + POOLS + i * POOL_STRIDE == link)?;
        Some((index, self.pool(index)?))
    }

    /// The sleepers forgotten in the first two pools; with `1`, what [`plan`] asks for is woken.
    fn look(&self) -> u32 {
        let pools = [self.pool(0), self.pool(1)];
        self.unread.fetch_add(pools.iter().filter(|p| p.is_none()).count() as u64, Relaxed);
        if self.mode == Mode::Wake {
            let linked = if pools[0].is_some_and(|p| p.awake.saturating_add(p.queued) > p.workers) { self.linked() } else { None };
            for (index, wanted) in plan(pools, linked).into_iter().flatten() {
                // SAFETY: the title's function, compared whole in `install`, with its own pool.
                unsafe {
                    let wake: unsafe extern "C" fn(usize, u32) = std::mem::transmute(self.base + WAKE);
                    wake(self.base + POOLS + index * POOL_STRIDE, wanted);
                }
                self.calls.fetch_add(1, Relaxed);
            }
        }
        pools.into_iter().flatten().map(Pool::forgotten).sum()
    }

    /// On the main thread, as it is known: `LEONIDA_MAIN_PRIORITY`.
    #[cold]
    fn raise(&self) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority};
        if self.priority == 0 {
            return;
        }
        // SAFETY (the two): this thread's own handle.
        let before = unsafe { GetThreadPriority(GetCurrentThread()) };
        // Only ever raised; what cannot be read (`i32::MAX`) is left too.
        if before >= self.priority {
            tracing::info!("LEONIDA_MAIN_PRIORITY: the main thread left at {before}");
        } else if unsafe { SetThreadPriority(GetCurrentThread(), self.priority) } != 0 {
            tracing::info!("the main thread's priority from {before} to {} (LEONIDA_MAIN_PRIORITY)", self.priority);
        } else {
            tracing::warn!("LEONIDA_MAIN_PRIORITY: not raised ({})", std::io::Error::last_os_error());
        }
    }

    /// Every 30 seconds, one line.
    fn report(&self) {
        // The main thread's alone.
        static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        let Ok(mut last) = LAST.try_lock() else { return };
        if last.get_or_insert_with(Instant::now).elapsed().as_secs() < 30 {
            return;
        }
        *last = Some(Instant::now());
        let frames = self.frames.swap(0, Relaxed).max(1) as f64;
        tracing::info!(
            "join wake ({}), the main thread per frame over {frames:.0} frames: for tasks, {}; for descriptors, {}; the \
             title's wake called {:.2} times; a pool not read {} times",
            if self.mode == Mode::Wake { "those sleepers woken" } else { "counted, nothing woken" },
            self.tasks.take(frames),
            self.descriptors.take(frames),
            self.calls.swap(0, Relaxed) as f64 / frames,
            self.unread.swap(0, Relaxed),
        );
    }
}

unsafe extern "C" fn wait_begins(regs: *mut Regs) {
    let Some(placed) = PLACED.get() else { return };
    // SAFETY: the saved registers of `callhook`.
    let (graph, back) = unsafe { ((*regs).rcx, (*regs).ret as usize) };
    let world = back == placed.base + WORLD_WAIT_RETURN;
    let me = thread_id();
    match placed.main.load(Relaxed) {
        0 if world => {
            placed.main.store(me, Relaxed);
            placed.raise();
        }
        main if main == me => {}
        _ => return,
    }
    if placed.mode == Mode::Off {
        return;
    }
    if world {
        placed.frames.fetch_add(1, Relaxed);
        placed.report();
    }
    // SAFETY: the graph the title is about to wait for: its count of jobs (+0x48) and of tasks (+0xB0),
    // which the function waits for only when neither is 0.
    let waits = graph != 0 && unsafe { ((graph + 0x48) as *const u32).read() != 0 && ((graph + 0xB0) as *const u32).read() != 0 };
    if waits {
        let start = Instant::now();
        OPEN.set(Some((graph, start, placed.look())));
    }
}

unsafe extern "C" fn wait_ends(regs: *mut Regs) {
    // SAFETY: the saved registers of `callhook`.
    let graph = unsafe { (*regs).rcx };
    let Some((of, start, sleepers)) = OPEN.get() else { return };
    if of == graph {
        OPEN.set(None);
        if let Some(placed) = PLACED.get() {
            placed.tasks.add(start.elapsed().as_nanos() as u64, sleepers);
        }
    }
}

/// In place of the title's wait for an event, at the one call that waits for a descriptor.
unsafe extern "system" fn descriptor_wait(event: usize) -> u32 {
    let Some(placed) = PLACED.get() else { return 0 };
    // SAFETY: the function the call named, compared in `install`, with its own argument.
    let wait = || unsafe {
        let wait: unsafe extern "system" fn(usize) -> u32 = std::mem::transmute(placed.base + EVENT_WAIT);
        wait(event)
    };
    if placed.main.load(Relaxed) != thread_id() {
        return wait();
    }
    let start = Instant::now();
    let sleepers = placed.look();
    let result = wait();
    placed.descriptors.add(start.elapsed().as_nanos() as u64, sleepers);
    result
}

/// Places the count, or the count and the wakes, as `LEONIDA_JOIN_WAKE` asks, in the image at `base`,
/// before the title runs.
pub fn install(hash: &str, base: usize) {
    let value = std::env::var("LEONIDA_JOIN_WAKE").ok();
    let mode = parse(value.as_deref()).unwrap_or_else(|| {
        tracing::warn!("LEONIDA_JOIN_WAKE={}: not 0, count or 1; off", value.as_deref().unwrap_or_default());
        Mode::Off
    });
    let value = std::env::var("LEONIDA_MAIN_PRIORITY").ok();
    let priority = parse_priority(value.as_deref()).unwrap_or_else(|| {
        tracing::warn!("LEONIDA_MAIN_PRIORITY={}: not 0, 1 or 2; off", value.as_deref().unwrap_or_default());
        0
    });
    if mode == Mode::Off && priority == 0 {
        return;
    }
    if hash != BUILD {
        tracing::warn!("LEONIDA_JOIN_WAKE, LEONIDA_MAIN_PRIORITY: another build of the title; off");
        return;
    }
    let code: [(usize, &[u8]); 9] = [
        (WAIT, &WAIT_BYTES),
        (WAIT_END, &WAIT_END_BYTES),
        (WAIT_END + WAIT_END_BYTES.len(), &WAIT_END_AFTER),
        (WAKE, &WAKE_BYTES),
        (MAKE_POOL, &MAKE_POOL_BYTES),
        (TAKE_JOB, &TAKE_JOB_BYTES),
        (LEVEL_EMPTY, &LEVEL_EMPTY_BYTES),
        (DESCRIPTOR_WAIT, &DESCRIPTOR_WAIT_BYTES),
        (EVENT_WAIT, &EVENT_WAIT_BYTES),
    ];
    for (at, bytes) in code {
        // SAFETY: code of the image of that build, mapped.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } != bytes {
            tracing::warn!("LEONIDA_JOIN_WAKE, LEONIDA_MAIN_PRIORITY: other code at {at:#x}; off");
            return;
        }
    }
    let placed = Placed {
        base,
        mode,
        priority,
        main: AtomicU32::new(0),
        frames: AtomicU64::new(0),
        tasks: Waits::default(),
        descriptors: Waits::default(),
        unread: AtomicU64::new(0),
        calls: AtomicU64::new(0),
    };
    if PLACED.set(placed).is_err() {
        return;
    }
    // SAFETY (the three): the code compared above, before the title runs; nothing jumps inside the bytes replaced
    // (an entry's, one instruction's, one call's).
    if mode != Mode::Off
        && let Err(e) = unsafe { callhook::hook_entry(base + WAIT_END, &WAIT_END_BYTES, wait_ends) }
    {
        tracing::warn!("LEONIDA_JOIN_WAKE: the wait's end not placed ({e:#}); off");
        return;
    }
    if let Err(e) = unsafe { callhook::hook_entry(base + WAIT, &WAIT_BYTES, wait_begins) } {
        tracing::warn!("LEONIDA_JOIN_WAKE, LEONIDA_MAIN_PRIORITY: the wait's start not placed ({e:#}); off");
        return;
    }
    if mode == Mode::Off {
        return;
    }
    if let Err(e) =
        unsafe { leonida_loader::call_site(base + DESCRIPTOR_WAIT, &DESCRIPTOR_WAIT_BYTES, descriptor_wait as *const () as usize) }
    {
        tracing::warn!("LEONIDA_JOIN_WAKE: the wait for descriptors not placed ({e})");
    }
    tracing::info!(
        "join wake: {} (LEONIDA_JOIN_WAKE)",
        if mode == Mode::Wake { "the main thread wakes the workers its jobs lack" } else { "counted, nothing woken" },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_read_as_documented() {
        for off in ["0", " OFF ", "false", "no"] {
            assert_eq!(parse(Some(off)), Some(Mode::Off));
        }
        for unset in [None, Some("")] {
            assert_eq!(parse(unset), Some(Mode::Wake), "the default");
        }
        assert_eq!(parse(Some("Count")), Some(Mode::Count));
        assert_eq!(parse(Some("1")), Some(Mode::Wake));
        assert_eq!(parse(Some("all")), None);
    }

    #[test]
    fn only_a_job_with_nobody_on_the_way_is_forgotten() {
        let pool = |awake, queued| Pool { workers: 8, awake, queued };
        assert_eq!(pool(3, 0).forgotten(), 0);
        assert_eq!(pool(3, 2).forgotten(), 2);
        assert_eq!(pool(3, 2).wanted(), 5);
        // More jobs than sleepers: the sleepers there are; none asleep: none.
        assert_eq!(pool(6, 40).forgotten(), 2);
        assert_eq!(pool(8, 40).forgotten(), 0);
    }

    #[test]
    fn the_main_thread_is_raised_only_when_asked() {
        for off in [None, Some(""), Some("0"), Some("off")] {
            assert_eq!(parse_priority(off), Some(0));
        }
        assert_eq!(parse_priority(Some(" on ")), Some(1));
        assert_eq!(parse_priority(Some("2")), Some(2));
        for not in ["-1", "3", "15", "typo"] {
            assert_eq!(parse_priority(Some(not)), None, "{not}");
        }
    }

    #[test]
    fn jobs_the_first_pool_has_no_worker_for_are_asked_of_the_one_it_is_linked_to() {
        let pool = |awake, queued| Pool { workers: 8, awake, queued };
        // Room in the first: nothing for the linked one.
        assert_eq!(plan([Some(pool(3, 2)), None], Some((2, pool(0, 0)))), [Some((0, 5)), None, None]);
        // 5 sleepers for 9 jobs: 4 for the linked one.
        assert_eq!(plan([Some(pool(3, 9)), None], Some((2, pool(1, 0)))), [Some((0, 8)), None, Some((2, 5))]);
        // Linked to the second, which has jobs of its own: one call, for the larger number.
        assert_eq!(plan([Some(pool(8, 4)), Some(pool(1, 1))], Some((1, pool(1, 1)))), [None, Some((1, 5)), None]);
        assert_eq!(plan([Some(pool(8, 1)), Some(pool(1, 6))], Some((1, pool(1, 6)))), [None, Some((1, 7)), None]);
        // Linked to the second, which has none.
        assert_eq!(plan([Some(pool(8, 4)), Some(pool(1, 0))], Some((1, pool(1, 0)))), [None, None, Some((1, 5))]);
        // All awake, not linked, or linked to itself: nothing more.
        assert_eq!(plan([Some(pool(8, 4)), None], Some((2, pool(8, 0)))), [None; 3]);
        assert_eq!(plan([Some(pool(8, 4)), None], None), [None; 3]);
        assert_eq!(plan([Some(pool(8, 4)), None], Some((0, pool(8, 4)))), [None; 3]);
        assert_eq!(plan([None, None], Some((2, pool(0, 0)))), [None; 3]);
    }

    /// A pool as the title lays it out: 3 workers, 2 levels.
    struct Laid {
        pool: Box<[u64; 8]>,
        workers: Box<[u64; 3 * WORKER_STRIDE / 8]>,
        levels: Vec<u64>,
    }

    fn laid(awake: [u32; 3], counts: [(u32, u32); 2]) -> Laid {
        let mut l = Laid {
            pool: Box::new([0; 8]),
            workers: Box::new([0; 3 * WORKER_STRIDE / 8]),
            levels: vec![0; 2 * LEVEL_STRIDE / 8],
        };
        for (w, on) in awake.into_iter().enumerate() {
            l.workers[(w * WORKER_STRIDE + WORKER_AWAKE) / 8] = u64::from(on);
        }
        for (level, (put, taken)) in counts.into_iter().enumerate() {
            l.levels[level * LEVEL_STRIDE / 8] = u64::from(put) | u64::from(taken) << 32;
        }
        l.pool[0] = l.workers.as_ptr() as u64;
        l.pool[1] = l.levels.as_ptr() as u64;
        l.pool[2] = 1 | 3 << 32; // the second pool, 3 workers
        l.pool[3] = 1; // its highest level
        l
    }

    #[test]
    fn a_pool_reads_as_the_title_lays_it_out() {
        let l = laid([1, 0, 0], [(7, 5), (u32::MAX.wrapping_add(2), u32::MAX)]);
        // SAFETY: the pool laid out above.
        let read = |index| unsafe { pool(l.pool.as_ptr() as usize, index) };
        assert_eq!(read(1), Some(Pool { workers: 3, awake: 1, queued: 4 }));
        assert_eq!(read(0), None, "another pool's number");
        let torn = laid([0; 3], [(5, 7), (3, 3)]);
        // SAFETY: as above.
        assert_eq!(unsafe { pool(torn.pool.as_ptr() as usize, 1) }, Some(Pool { workers: 3, awake: 0, queued: 0 }));
        // SAFETY: a pool not made yet.
        assert_eq!(unsafe { pool([0u64; 8].as_ptr() as usize, 0) }, None);
    }

    #[test]
    fn the_descriptor_call_names_the_event_wait() {
        assert!(callhook::is_call_to(&DESCRIPTOR_WAIT_BYTES, DESCRIPTOR_WAIT, EVENT_WAIT));
    }

    #[test]
    fn the_waits_begun_with_a_job_forgotten_are_counted_apart() {
        let w = Waits::default();
        w.add(2_000_000, 0);
        w.add(1_000_000, 3);
        let line = w.take(1.0);
        assert!(line.starts_with("2.00 waits of 3.000 ms in all, 1.00 of them (1.000 ms)"), "{line}");
        assert!(line.contains("(3.0 such sleepers each)"), "{line}");
        assert!(w.take(1.0).starts_with("0.00 waits"));
    }
}
