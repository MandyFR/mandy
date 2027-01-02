//! Where a frame waits: what the engine's main and render threads wait for, and what its workers do meanwhile; and a main thread that looks before it sleeps.
//!
//! The main thread begins one graph of jobs after another and waits for each at a fixed place. It sleeps there at an event of the system's, does no job
//! itself, and is up again some tens of microseconds after the last job is done. With the render thread it meets once a frame, each waiting for the other.
//!
//! `LEONIDA_NATIVE_WAITS=1` (off) says where the time goes. The two threads only write down where they wait; a thread of ours looks some two thousand times
//! a second, at them and at the two pools of workers. A line for each place: how long a frame is there, how many workers have a job in hand, for how much
//! of that time it is two at the most, and for how much a job is queued while a worker sleeps, which is time a wake would have saved.
//!
//! `LEONIDA_NATIVE_WAIT_LOOK=<microseconds>` (50 where the processor has room, `0`: not at all): the main
//! thread looks on for so long whether the graph is done before it goes to sleep as the engine has
//! it. If it is done by then the engine's function finds nothing to wait for, as it does when the jobs were quicker; nobody has to wake anybody. It costs a
//! processor for that time.
//!
//! A wait of the main thread's of more than 5 ms is remembered for a moment, with the places in the engine's code that led to it: a long frame's line
//! names the longest ([`longest`]). That is two looks at the clock for a wait that has something to wait for, and a microsecond or two more for a long
//! one. `LEONIDA_NATIVE_WAIT_PLACES=0`: it is not.
use std::arch::x86_64::_mm_pause;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

const COUNTS: &str = "LEONIDA_NATIVE_WAITS";
const LOOKS: &str = "LEONIDA_NATIVE_WAIT_LOOK";
const PLACES: &str = "LEONIDA_NATIVE_WAIT_PLACES";

/// A function's beginning: `push rsi; sub rsp, 20h`.
const ENTRY: [u8; 5] = [0x56, 0x48, 0x83, 0xEC, 0x20];
/// The wait for a graph (its count of open ends at [`OPEN`]), and that for one of the counts in a row (a table of which, the counts, the number).
const GRAPH: usize = 0x0509_8940;
const ONE_OF: usize = 0x005D_F600;
const OPEN: usize = 0x48;
/// Where the main thread's wait for the world's update returns to, once a frame: by that it is known.
const WORLD: usize = 0x0067_B779;

/// The calls by which the render thread waits for a frame's list and for the main thread, and the main thread for the render thread.
const LIST: (usize, [u8; 5], usize) = (0x023C_F4D7, [0xE8, 0x04, 0xE2, 0x3E, 0xFF], 0x017B_D6E0);
const MAIN: (usize, [u8; 5], usize) = (0x023C_F5B4, [0xE8, 0x27, 0xE1, 0x3E, 0xFF], 0x017B_D6E0);
const RENDER: (usize, [u8; 5], usize) = (0x023C_F730, [0xE8, 0x7B, 0xF7, 0xFF, 0xFF], 0x023C_EEB0);

static WAIT_GRAPH: AtomicUsize = AtomicUsize::new(0);
static WAIT_ONE_OF: AtomicUsize = AtomicUsize::new(0);

/// Between two looks of the thread that counts.
const BETWEEN: Duration = Duration::from_micros(500);

struct State {
    base: usize,
    end: usize,
    counts: bool,
    look: Duration,
    /// Long waits are remembered.
    places: bool,
    long: Mutex<[Option<Long>; KEPT]>,
    /// The main thread's number (nought: not known yet).
    main: AtomicU32,
    /// Where the two threads wait now (nought: they do not).
    main_at: Alone,
    render_at: Alone,
    frames: AtomicU64,
    /// Waits of the main thread's that had something to wait for, and of those that were looked at: which were done in time, and not.
    waits: AtomicU64,
    done: AtomicU64,
    slept: AtomicU64,
    seen: Mutex<Seen>,
}

/// A wait of the main thread's is a long one from here on. (Waking a thread takes some tens of microseconds, a usual frame's longest wait some
/// milliseconds.)
const LONG: Duration = Duration::from_millis(5);
/// So many of them are kept, for so long: a picture is shown a few frames after what it waited for.
const KEPT: usize = 16;
const KEPT_FOR: Duration = Duration::from_secs(2);
/// So many places of the engine's tell where it was: the nearest are often functions that wait for whoever calls them.
const UP: usize = 3;

/// One such wait.
#[derive(Clone, Copy)]
struct Long {
    over: Instant,
    took: Duration,
    what: &'static str,
    /// The nearest first (nought: no more are known).
    places: [usize; UP],
}

impl std::fmt::Display for Long {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let places: Vec<_> = self.places.iter().filter(|&&at| at != 0).map(|at| format!("+{at:#x}")).collect();
        let places = if places.is_empty() { "a place nobody knows".to_owned() } else { places.join(" < ") };
        write!(f, "{:.1} ms for {}, at {places}", self.took.as_secs_f64() * 1000.0, self.what)
    }
}

/// Keeps one more: in the place of one that is long over, or else of the shortest, if that is shorter.
fn keep(kept: &mut [Option<Long>; KEPT], one: Long) {
    let worth = |l: &Option<Long>| l.filter(|l| one.over.saturating_duration_since(l.over) < KEPT_FOR).map_or(Duration::ZERO, |l| l.took);
    if let Some(least) = kept.iter_mut().min_by_key(|l| worth(l)).filter(|l| worth(l) < one.took) {
        *least = Some(one);
    }
}

/// For a long frame's line: the longest of those that ended in its `tick`, and the longest since `from` that did not, if it was longer. None: there was
/// no long one.
fn longest_of(kept: &[Option<Long>], tick: Option<[Instant; 2]>, from: Option<Instant>) -> Option<String> {
    let inside = |l: &Long| tick.is_some_and(|[began, ended]| (began..=ended).contains(&l.over));
    let most = |those: &dyn Fn(&Long) -> bool| kept.iter().flatten().filter(|l| those(l)).max_by_key(|l| l.took);
    let within = most(&inside);
    let beside = most(&|l| !inside(l) && from.is_none_or(|from| l.over >= from)).filter(|l| within.is_none_or(|w| w.took < l.took));
    let within = within.map(|l| format!("the main thread's longest wait in it was {l}"));
    let where_ = if tick.is_some() { "outside of that tick " } else { "" };
    let beside = beside.map(|l| format!("{where_}the main thread waited {l}"));
    let both: Vec<_> = within.into_iter().chain(beside).collect();
    (!both.is_empty()).then(|| both.join("; "))
}

/// (On a line of its own: another thread reads it all the time.)
#[repr(align(128))]
struct Alone(AtomicUsize);

static STATE: OnceLock<State> = OnceLock::new();

/// What was seen since the last line, by the place of the main thread and that of the render thread.
#[derive(Default)]
struct Seen {
    main: BTreeMap<usize, Place>,
    render: BTreeMap<usize, Place>,
}

/// So long somebody was at a place, and what the workers did (times and numbers of workers and jobs together, in seconds).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Place {
    time: f64,
    busy: f64,
    queued: f64,
    /// Of `time`: with two workers at the most that have a job, and with a job queued beside a worker that sleeps.
    few: f64,
    left: f64,
}

/// The workers of the two pools at one moment.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Workers {
    pub all: u32,
    /// Those that are not asleep, and those of them that look for a job.
    pub awake: u32,
    pub looking: u32,
    pub queued: u32,
}

impl Place {
    fn add(&mut self, time: f64, w: Workers) {
        let busy = w.awake.saturating_sub(w.looking);
        self.time += time;
        self.busy += time * f64::from(busy);
        self.queued += time * f64::from(w.queued);
        self.few += if busy <= 2 { time } else { 0.0 };
        // (Whoever looks finds it.)
        self.left += if w.queued > w.looking && w.awake < w.all { time } else { 0.0 };
    }

    fn say(&self, frames: f64) -> String {
        let of = |part: f64| 100.0 * part / self.time.max(1e-9);
        format!(
            "{:.2} ms ({:.1} workers busy, two at the most for {:.0} %, {:.1} jobs queued, one beside a sleeper for {:.0} %)",
            1000.0 * self.time / frames,
            self.busy / self.time.max(1e-9),
            of(self.few),
            self.queued / self.time.max(1e-9),
            of(self.left)
        )
    }
}

impl State {
    /// A place of the engine's that called us: the first one on the way up.
    fn caller(&self) -> usize {
        self.callers::<8>()[0]
    }

    /// The nearest places of the engine's that led to us, of the last `N` calls.
    fn callers<const N: usize>(&self) -> [usize; UP] {
        let (mut up, mut places) = ([std::ptr::null_mut(); N], [0; UP]);
        // SAFETY: room for as many as it is told.
        let n = unsafe { RtlCaptureStackBackTrace(1, up.len() as u32, up.as_mut_ptr(), std::ptr::null_mut()) };
        let engines = up[..usize::from(n)].iter().map(|&at| at as usize).filter(|at| (self.base..self.end).contains(at));
        places.iter_mut().zip(engines).for_each(|(place, at)| *place = at - self.base);
        places
    }

    /// The main thread waits in `engines` for `what`. If that is long it is remembered, with where it was.
    fn timed(&self, what: &'static str, places: impl FnOnce() -> [usize; UP], engines: impl FnOnce()) {
        if !self.places {
            return engines();
        }
        let began = Instant::now();
        engines();
        let over = Instant::now();
        let took = over.saturating_duration_since(began);
        if took > LONG {
            let one = Long { over, took, what, places: places() };
            keep(&mut self.long.lock().unwrap_or_else(PoisonError::into_inner), one);
        }
    }

    fn is_main(&self) -> bool {
        // SAFETY: no requirement.
        self.main.load(Relaxed) == unsafe { GetCurrentThreadId() }
    }

    /// The calling thread is about to wait in `engines` until `open` is nought.
    fn waits(&self, open: Option<&AtomicU32>, engines: impl FnOnce()) {
        let known = self.main.load(Relaxed) != 0;
        // (Who called costs a microsecond or two: only until the main thread is known, and for the counts.)
        let at = if !known || self.counts && self.is_main() { self.caller() } else { 0 };
        if !known && at == WORLD {
            // SAFETY: no requirement.
            self.main.store(unsafe { GetCurrentThreadId() }, Relaxed);
        }
        if !self.is_main() {
            return engines();
        }
        if at == WORLD {
            self.frames.fetch_add(1, Relaxed);
        }
        let Some(open) = open.filter(|open| open.load(Acquire) != 0) else { return engines() };
        self.waits.fetch_add(1, Relaxed);
        if self.counts {
            self.main_at.0.store(at, Relaxed);
        }
        let waits = || {
            if !self.look.is_zero() {
                if look_on(open, self.look) { &self.done } else { &self.slept }.fetch_add(1, Relaxed);
            }
            engines();
        };
        self.timed("its jobs", || self.callers::<24>(), waits);
        self.main_at.0.store(0, Relaxed);
    }

    /// One look at both threads and the workers, `time` after the one before.
    fn see(&self, time: Duration, w: Workers) {
        let time = time.as_secs_f64();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.main.entry(self.main_at.0.load(Relaxed)).or_default().add(time, w);
        seen.render.entry(self.render_at.0.load(Relaxed)).or_default().add(time, w);
    }

    fn lines(&self) -> Vec<String> {
        let take = |n: &AtomicU64| n.swap(0, Relaxed);
        let (frames, waits, done, slept) = (take(&self.frames), take(&self.waits), take(&self.done), take(&self.slept));
        let seen = std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner));
        if frames == 0 {
            return Vec::new();
        }
        let each = frames as f64;
        let mut lines = Vec::new();
        if !self.look.is_zero() {
            lines.push(format!(
                "waits: the main thread looks on for {} us: {frames} frames of {:.1} waits; {:.1} of them were over by then, {:.1} slept",
                self.look.as_micros(),
                waits as f64 / each,
                done as f64 / each,
                slept as f64 / each
            ));
        }
        if self.counts {
            for (who, places) in [("main", seen.main), ("render", seen.render)] {
                let mut places: Vec<_> = places.into_iter().collect();
                places.sort_by(|a, b| b.1.time.total_cmp(&a.1.time));
                let of = |at: usize| match at {
                    0 => "goes on".to_string(),
                    at if at == RENDER.0 + 5 => format!("waits for the render thread (+{at:#x})"),
                    at if at == LIST.0 + 5 => format!("waits for the frame's list (+{at:#x})"),
                    at if at == MAIN.0 + 5 => format!("waits for the main thread (+{at:#x})"),
                    at => format!("waits at +{at:#x}"),
                };
                let all: Vec<_> = places.iter().map(|(at, p)| format!("{} {}", of(*at), p.say(each))).collect();
                lines.push(format!("waits: the {who} thread, {frames} frames, each: {}", all.join("; ")));
            }
        }
        lines
    }
}

/// Looks until `open` is nought or the time is over. Whether it is nought.
fn look_on(open: &AtomicU32, most: Duration) -> bool {
    let began = Instant::now();
    loop {
        for _ in 0..8 {
            if open.load(Acquire) == 0 {
                return true;
            }
            _mm_pause();
        }
        if began.elapsed() >= most {
            return false;
        }
    }
}

/// In front of the engine's wait for a graph.
unsafe extern "system" fn graph(of: usize) {
    // SAFETY: the function this stands in front of, with its argument.
    let engines = || unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize)>(WAIT_GRAPH.load(Relaxed))(of) };
    match STATE.get() {
        // SAFETY: the graph's own count, which the threads that end its jobs change with locked instructions.
        Some(state) => state.waits(Some(unsafe { &*((of + OPEN) as *const AtomicU32) }), engines),
        None => engines(),
    }
}

/// The count number `n` of a table stands for among `counts`, if it has one: where the engine's function finds it.
///
/// # Safety
/// The arguments of [`ONE_OF`].
unsafe fn one(table: usize, counts: usize, n: u8) -> Option<&'static AtomicU32> {
    // SAFETY: by contract: rows of 20 bytes, and counts 16 apart.
    unsafe {
        let row = table + 20 * usize::from(n);
        let (there, which) = (((row + 8) as *const i32).read(), ((row + 0x10) as *const i8).read());
        (there >= 0 && which >= 0).then(|| &*((counts + 16 * which as usize) as *const AtomicU32))
    }
}

/// In front of its wait for one count of several.
unsafe extern "system" fn one_of(table: usize, counts: usize, n: u8) {
    // SAFETY: as above.
    let engines = || unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize, usize, u8)>(WAIT_ONE_OF.load(Relaxed))(table, counts, n) };
    match STATE.get() {
        // SAFETY: the engine's own arguments.
        Some(state) => state.waits(unsafe { one(table, counts, n) }, engines),
        None => engines(),
    }
}

/// `engines` waits; the place says so meanwhile.
fn at(place: impl Fn(&State) -> &Alone, call: usize, engines: impl FnOnce()) {
    if let Some(state) = STATE.get() {
        place(state).0.store(call + 5, Relaxed);
        engines();
        place(state).0.store(0, Relaxed);
    } else {
        engines();
    }
}

/// The engine's function a call of these is to.
///
/// # Safety
/// Of the program these stand in.
unsafe fn semaphore(call: &(usize, [u8; 5], usize), of: usize) {
    let base = STATE.get().map_or(0, |s| s.base);
    // SAFETY: by contract; what takes no argument leaves it alone.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize)>(base + call.2)(of) }
}

unsafe extern "system" fn for_the_list(of: usize) {
    // SAFETY (all three): in place of the engine's call.
    super::round::list(|| at(|s| &s.render_at, LIST.0, || unsafe { semaphore(&LIST, of) }));
}
unsafe extern "system" fn for_the_main_thread(of: usize) {
    super::round::main(|| at(|s| &s.render_at, MAIN.0, || unsafe { semaphore(&MAIN, of) }));
}
unsafe extern "system" fn for_the_render_thread(of: usize) {
    at(|s| &s.main_at, RENDER.0, || {
        let engines = || unsafe { semaphore(&RENDER, of) };
        match STATE.get() {
            Some(state) => state.timed("the render thread", || [RENDER.0 + 5, 0, 0], engines),
            None => engines(),
        }
    });
}

/// The main thread by Windows' number, once it is known.
pub(crate) fn main_thread() -> Option<u32> {
    STATE.get().map(|s| s.main.load(Relaxed)).filter(|&thread| thread != 0)
}

/// What a long frame's line says of the main thread's waits: the longest of those in its `tick` (when that began and ended), and one that was longer
/// than that and ended elsewhere, no longer ago than `within`.
pub(crate) fn longest(tick: Option<[Instant; 2]>, within: Duration) -> Option<String> {
    let kept = *STATE.get()?.long.lock().unwrap_or_else(PoisonError::into_inner);
    longest_of(&kept, tick, Instant::now().checked_sub(within))
}

/// What happened since the last time, for the log.
pub(crate) fn lines() -> Vec<String> {
    STATE.get().map_or(Vec::new(), State::lines)
}

/// Whether the workers have to say how many of them look for a job ([`super::jobs`]).
pub(super) fn counted() -> bool {
    leonida_native_core::switch::on(COUNTS)
}

/// What nothing said means: about what Windows takes to wake a thread.
const USUAL: Duration = Duration::from_micros(50);

/// So many microseconds, 20,000 at the most.
fn micros(value: Option<&str>) -> Option<Duration> {
    match value.map(str::trim) {
        None | Some("") => Some(USUAL),
        Some(n) => n.parse().ok().filter(|&n| n <= 20_000).map(Duration::from_micros),
    }
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    let (counts, places) = (counted(), crate::render::stays_on(PLACES));
    let asked = std::env::var(LOOKS).ok();
    let nothing_said = asked.as_deref().is_none_or(|v| v.trim().is_empty());
    let look = if nothing_said && !crate::render::has_room() { Some(Duration::ZERO) } else { micros(asked.as_deref()) }.unwrap_or_else(|| {
        tracing::warn!("the engine: {LOOKS}={} says nothing: microseconds, 20000 at the most", asked.unwrap_or_default());
        Duration::ZERO
    });
    let rounds = super::round::wanted();
    let main_threads = counts || places || !look.is_zero();
    if !main_threads && !rounds {
        return Ok(());
    }
    let state = State {
        base,
        // SAFETY: the program mapped at `base`.
        end: base + unsafe { size(base) },
        counts,
        look,
        places,
        long: Mutex::default(),
        main: AtomicU32::new(0),
        main_at: Alone(AtomicUsize::new(0)),
        render_at: Alone(AtomicUsize::new(0)),
        frames: AtomicU64::new(0),
        waits: AtomicU64::new(0),
        done: AtomicU64::new(0),
        slept: AtomicU64::new(0),
        seen: Mutex::default(),
    };
    if STATE.set(state).is_err() {
        return Ok(());
    }
    for (rva, ours, engines) in [(GRAPH, graph as *const () as usize, &WAIT_GRAPH), (ONE_OF, one_of as *const () as usize, &WAIT_ONE_OF)].into_iter().filter(|_| main_threads) {
        // SAFETY: by contract; the bytes are compared, and ours take what the engine's do.
        unsafe { leonida_native_loader::detour(base + rva, &ENTRY, &[], ours, engines) }.map_err(|e| format!("the engine: a wait at +{rva:#x}: {e}"))?;
    }
    let calls = [
        (&RENDER, for_the_render_thread as *const () as usize, counts || places),
        (&LIST, for_the_list as *const () as usize, counts),
        (&MAIN, for_the_main_thread as *const () as usize, counts),
    ];
    for (call, ours, _) in calls.into_iter().filter(|call| call.2) {
        // SAFETY: as above.
        unsafe { leonida_native_loader::call_site(base + call.0, &call.1, ours) }.map_err(|e| format!("the engine: a wait at +{:#x}: {e}", call.0))?;
    }
    // (Else they come last of all: [`finish`].)
    if rounds && counts {
        super::round::hooked(Ok(()));
    }
    if counts {
        std::thread::Builder::new().name("pc-waits".into()).spawn(watch).map_err(|e| format!("the engine: its waits: {e}"))?;
    }
    tracing::info!(
        "the engine: its waits are {}; the main thread looks on for {} us, and its long waits are {} ({COUNTS}, {LOOKS}, {PLACES})",
        if counts { "counted" } else { "not counted" },
        look.as_micros(),
        if places { "remembered" } else { "not remembered" }
    );
    Ok(())
}

/// The two calls of a round, behind all repairs of the engine's code. One of those (`LEONIDA_RESET_ORDER`) knows its place by the whole function, and the call for
/// the frame's list lies in it: a byte of ours there, and it is left out. What it changes lies elsewhere in the function. (With [`COUNTS`] both calls are ours since
/// [`install`], and it is left out.)
///
/// # Safety
/// As [`super::finish`].
pub(super) unsafe fn finish(base: usize) {
    if super::round::wanted() && STATE.get().is_some_and(|s| !s.counts) {
        // SAFETY: by contract.
        super::round::hooked(unsafe { both_ends_of_a_round(base) });
    }
}

/// The render thread's waits for the frame's list and for the main thread go through ours ([`super::round`]): both, or none where the code is not what we know.
///
/// # Safety
/// As [`install`].
unsafe fn both_ends_of_a_round(base: usize) -> Result<(), String> {
    for (at, known, _) in [LIST, MAIN] {
        let mut code = [0; 5];
        if !super::image::read(base + at, &mut code) || code != known {
            return Err(format!("other code at +{at:#x}"));
        }
    }
    for ((at, known, _), ours) in [(LIST, for_the_list as *const () as usize), (MAIN, for_the_main_thread as *const () as usize)] {
        // SAFETY: by contract; the bytes are compared, and ours take what the engine's do.
        unsafe { leonida_native_loader::call_site(base + at, &known, ours) }.map_err(|e| format!("+{at:#x}: {e}"))?;
    }
    Ok(())
}

/// Makes the two calls in the program at `base`, with a function of the test's in place of the engine's: whether both lead there, and both times are measured.
#[cfg(test)]
pub(crate) fn a_round_is_measured(base: usize) -> bool {
    static CALLED: AtomicU32 = AtomicU32::new(0);
    extern "system" fn engines(of: usize) {
        CALLED.fetch_add(of as u32, Relaxed);
        std::thread::sleep(Duration::from_millis(3));
    }
    // mov rax, [engines]; jmp rax
    let mut code = [0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0];
    code[2..10].copy_from_slice(&(engines as *const () as usize).to_le_bytes());
    const { assert!(LIST.2 == MAIN.2) };
    // SAFETY (all three): the program is memory of the test's that may be written and run, and both calls are of five bytes.
    unsafe { ((base + LIST.2) as *mut [u8; 12]).write_unaligned(code) };
    for at in [LIST.0, MAIN.0].map(|at| base + at) {
        let call = unsafe { (at as *const [u8; 5]).read_unaligned() };
        let to = (at + 5).wrapping_add_signed(i32::from_le_bytes(call[1..].try_into().unwrap()) as isize);
        unsafe { std::mem::transmute::<usize, extern "system" fn(usize)>(to)(7) };
    }
    assert_eq!(CALLED.load(Relaxed), 14, "the engine's function, once for each");
    super::round::tests::waited_here().iter().all(|&took| took > 2.0)
}

/// The thread that looks.
fn watch() {
    let mut last = Instant::now();
    loop {
        std::thread::sleep(BETWEEN);
        let Some(state) = STATE.get() else { return };
        let now = Instant::now();
        let time = now - std::mem::replace(&mut last, now);
        if state.main.load(Relaxed) != 0
            && let Some(workers) = super::jobs::workers()
        {
            state.see(time, workers);
        }
    }
}

/// How large the program is in memory, by its own header.
///
/// # Safety
/// A program is mapped at `base`.
unsafe fn size(base: usize) -> usize {
    // SAFETY: by contract.
    unsafe { ((base + ((base + 0x3C) as *const u32).read() as usize + 24 + 56) as *const u32).read() as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(counts: bool, look: Duration) -> State {
        State {
            base: 0,
            end: 0,
            counts,
            look,
            places: true,
            long: Mutex::default(),
            main: AtomicU32::new(0),
            main_at: Alone(AtomicUsize::new(0)),
            render_at: Alone(AtomicUsize::new(0)),
            frames: AtomicU64::new(0),
            waits: AtomicU64::new(0),
            done: AtomicU64::new(0),
            slept: AtomicU64::new(0),
            seen: Mutex::default(),
        }
    }

    #[test]
    fn how_long_it_looks() {
        assert_eq!((micros(None), micros(Some("0"))), (Some(USUAL), Some(Duration::ZERO)));
        assert_eq!(micros(Some(" 3000 ")), Some(Duration::from_millis(3)));
        for not in ["-1", "20001", "a"] {
            assert_eq!(micros(Some(not)), None, "{not}");
        }
    }

    #[test]
    fn the_program_has_these_places() {
        let Some(file) = super::super::mapped::program() else { return };
        let there = |at, len| super::super::mapped::code(&file, at, len);
        for at in [GRAPH, ONE_OF] {
            assert_eq!(there(at, 5), Some(&ENTRY[..]), "+{at:#x}");
        }
        for (at, is, to) in [LIST, MAIN, RENDER] {
            assert_eq!(there(at, 5), Some(&is[..]), "+{at:#x}");
            assert_eq!((at + 5).wrapping_add_signed(i32::from_le_bytes(is[1..].try_into().unwrap()) as isize), to);
        }
    }

    #[test]
    fn a_look_ends_with_the_last_job_or_its_time() {
        let open = AtomicU32::new(2);
        let began = Instant::now();
        assert!(!look_on(&open, Duration::from_millis(3)));
        assert!(began.elapsed() >= Duration::from_millis(3));
        std::thread::scope(|s| {
            let looks = s.spawn(|| look_on(&open, Duration::from_secs(60)));
            open.fetch_sub(1, AcqRel);
            open.fetch_sub(1, AcqRel);
            assert!(looks.join().unwrap());
        });
    }

    /// Only the main thread looks on, and the engine's function is called once whatever was seen.
    #[test]
    fn the_engines_wait_always_follows() {
        let s = state(false, Duration::from_millis(1));
        let (open, calls) = (AtomicU32::new(1), std::cell::Cell::new(0));
        let engines = || calls.set(calls.get() + 1);
        s.waits(Some(&open), engines);
        assert_eq!((calls.get(), s.waits.load(Relaxed)), (1, 0), "nobody knows the main thread yet");
        s.main.store(unsafe { GetCurrentThreadId() }, Relaxed);
        s.waits(Some(&open), engines);
        s.waits(None, engines);
        open.store(0, Relaxed);
        s.waits(Some(&open), engines);
        assert_eq!((calls.get(), s.waits.load(Relaxed), s.slept.load(Relaxed), s.done.load(Relaxed)), (4, 1, 1, 0));
        assert_eq!(s.main_at.0.load(Relaxed), 0);
        std::thread::scope(|t| _ = t.spawn(|| s.waits(Some(&AtomicU32::new(1)), || ())));
        assert_eq!(s.waits.load(Relaxed), 1);
    }

    /// Where one of the two calls is another neither is ours, and a player who rules the line out has neither.
    #[test]
    fn a_round_has_both_its_ends_or_none() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, VirtualAlloc};
        const PAGE: usize = LIST.0 & !0xFFF;
        const { assert!(MAIN.0 & !0xFFF == PAGE) };
        // SAFETY (all): memory of the test's own, as far as the two calls lie into the program, which has those and nothing else in it.
        let base = unsafe { VirtualAlloc(std::ptr::null(), PAGE + 0x1000, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert!(base != 0 && !unsafe { VirtualAlloc((base + PAGE) as *const _, 0x1000, MEM_COMMIT, PAGE_EXECUTE_READWRITE) }.is_null());
        for (at, known, _) in [LIST, MAIN] {
            unsafe { ((base + at) as *mut [u8; 5]).write(known) };
        }
        let code = |at: usize| unsafe { ((base + at) as *const [u8; 5]).read() };
        let flip = |at: usize| unsafe { *((base + at) as *mut u8) ^= 1 };
        for at in [LIST.0, LIST.0 + 4, MAIN.0, MAIN.0 + 4] {
            flip(at);
            let was = [LIST.0, MAIN.0].map(code);
            assert!(unsafe { both_ends_of_a_round(base) }.is_err_and(|why| why.contains("other code at +0x23cf")), "+{at:#x}");
            assert_eq!([LIST.0, MAIN.0].map(code), was);
            flip(at);
        }
        assert_eq!([LIST.0, MAIN.0].map(code), [LIST.1, MAIN.1]);
        assert_eq!(unsafe { both_ends_of_a_round(base) }, Ok(()));
        assert!(code(LIST.0) != LIST.1 && code(MAIN.0) != MAIN.1);
    }

    /// (By the clock, with a sleep: longer than asked for on a busy PC, never shorter.)
    #[test]
    fn only_a_long_wait_of_the_main_thread_is_remembered() {
        let mut s = state(false, Duration::ZERO);
        // (The whole address space is the program's: this test's own functions are places in it.)
        s.end = usize::MAX;
        let open = AtomicU32::new(1);
        let sleeps = || std::thread::sleep(LONG + Duration::from_millis(1));
        let kept = |s: &State| s.long.lock().unwrap().iter().flatten().copied().collect::<Vec<_>>();
        s.waits(Some(&open), sleeps);
        assert!(kept(&s).is_empty(), "nobody knows the main thread yet");
        s.main.store(unsafe { GetCurrentThreadId() }, Relaxed);
        s.waits(None, sleeps);
        assert!(kept(&s).is_empty(), "there was nothing to wait for");
        // (On a busy PC a moment may last: then once more.)
        let short = (0..50).any(|_| {
            s.waits(Some(&open), || ());
            std::mem::take(&mut *s.long.lock().unwrap()).iter().flatten().count() == 0
        });
        assert!(short, "a short one");
        s.waits(Some(&open), sleeps);
        let [one] = kept(&s)[..] else { panic!("one") };
        assert!(one.took > LONG && one.what == "its jobs" && one.places.iter().all(|&at| at != 0), "{one}");
        std::thread::scope(|t| _ = t.spawn(|| s.waits(Some(&open), sleeps)));
        s.places = false;
        s.waits(Some(&open), sleeps);
        assert_eq!(kept(&s).len(), 1, "another thread's, and one with the switch off");
    }

    #[test]
    fn a_long_frames_line_has_the_longest_wait_and_where_it_was() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let one = |over, ms, what, places| Long { over: at(over), took: Duration::from_millis(ms), what, places };
        let mut kept = [None; KEPT];
        assert_eq!(longest_of(&kept, Some([at(0), at(100)]), None), None);
        keep(&mut kept, one(20, 9, "its jobs", [0x10, 0, 0]));
        keep(&mut kept, one(90, 45, "its jobs", [WORLD, 0x123, 0]));
        keep(&mut kept, one(130, 30, "the render thread", [RENDER.0 + 5, 0, 0]));
        let inside = "the main thread's longest wait in it was 45.0 ms for its jobs, at +0x67b779 < +0x123";
        assert_eq!(longest_of(&kept, Some([at(0), at(100)]), None).as_deref(), Some(inside));
        // One outside of the tick has a word if it was longer, and not too long ago.
        let outside = "outside of that tick the main thread waited 45.0 ms for its jobs, at +0x67b779 < +0x123";
        let both = format!("the main thread's longest wait in it was 30.0 ms for the render thread, at +0x23cf735; {outside}");
        assert_eq!(longest_of(&kept, Some([at(100), at(140)]), Some(at(50))), Some(both.clone()));
        assert_eq!(longest_of(&kept, Some([at(100), at(140)]), Some(at(95))).as_deref(), both.split_once("; ").map(|b| b.0));
        assert_eq!(longest_of(&kept, None, Some(at(200))), None);
        assert_eq!(longest_of(&kept, None, Some(at(50))).as_deref(), outside.strip_prefix("outside of that tick "), "no tick is known");
        // With no room left the shortest goes, and not for a shorter one; and those that are long over go first.
        (0..KEPT as u64).for_each(|i| keep(&mut kept, one(140 + i, 20 + i, "its jobs", [i as usize + 1, 0, 0])));
        keep(&mut kept, one(170, 6, "its jobs", [0x99, 0, 0]));
        let took = |kept: &[Option<Long>]| kept.iter().flatten().map(|l| l.took.as_millis()).min();
        assert_eq!((took(&kept), kept.iter().flatten().count()), (Some(22), KEPT));
        keep(&mut kept, one(5000, 6, "its jobs", [0x99, 0, 0]));
        assert_eq!(took(&kept), Some(6));
    }

    /// Two looks at the clock and a call through two functions: a million of them.
    #[test]
    fn a_wait_that_is_over_at_once_costs_next_to_nothing() {
        let s = state(false, Duration::ZERO);
        s.main.store(unsafe { GetCurrentThreadId() }, Relaxed);
        let (open, began) = (AtomicU32::new(1), Instant::now());
        (0..1_000_000).for_each(|_| s.waits(Some(&open), || ()));
        let took = began.elapsed();
        println!("a wait with its time: {:.1} ns", took.as_nanos() as f64 / 1e6);
        assert!(took < Duration::from_secs(5), "{took:?} for a million");
    }

    #[test]
    fn one_count_of_several() {
        let counts = [AtomicU32::new(10), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(14)];
        // Rows of five words: the third says whether there is one, the byte at 16 which.
        let mut table = [0i32; 15];
        (table[4], table[9], table[7], table[14]) = (1, 0, -1, 0x80);
        let of = |n| unsafe { one(table.as_ptr() as usize, counts.as_ptr() as usize, n) }.map(|c| c.load(Relaxed));
        assert_eq!([of(0), of(1), of(2)], [Some(14), None, None]);
    }

    #[test]
    fn what_the_workers_did_is_weighed_by_time() {
        let s = state(true, Duration::ZERO);
        let ms = Duration::from_millis;
        s.frames.store(2, Relaxed);
        s.main_at.0.store(WORLD, Relaxed);
        s.see(ms(3), Workers { all: 13, awake: 3, looking: 1, queued: 4 });
        s.see(ms(1), Workers { all: 13, awake: 10, looking: 0, queued: 0 });
        s.main_at.0.store(0, Relaxed);
        s.see(ms(4), Workers { all: 13, awake: 13, looking: 0, queued: 9 });
        let lines = s.lines();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("waits at +0x67b779 2.00 ms (4.0 workers busy, two at the most for 75 %, 3.0 jobs queued, one beside a sleeper for 75 %)"), "{}", lines[0]);
        assert!(lines[0].contains("goes on 2.00 ms (13.0 workers busy, two at the most for 0 %, 9.0 jobs queued, one beside a sleeper for 0 %)"), "{}", lines[0]);
        assert!(s.lines().is_empty());
    }
}
