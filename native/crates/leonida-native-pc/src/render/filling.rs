//! What compiling takes of the PC's memory, and an end to it before the PC stands still (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! A driver's compiler can take memory over a single program until there is none left. Windows then puts away what everybody else has, and nothing on
//! the PC answers any more, for minutes. Nobody can stop a compiler but by ending its process. So the process that compiles looks at itself, and ends as
//! one that crashed does when most of the PC's memory is its own and little is left. Whoever started it goes on from there ([`super::broken`]): what was
//! in hand is made alone, and what does it again alone is left out from then on.
//!
//! In play the same can come from a pipeline that was not made before. How much memory the game itself has says nothing there, so what counts is one
//! program the driver has been at for far longer than any takes, and how much has come since it began ([`guard`]). That pipeline is then left out from
//! the next start on, and the game begins again by itself.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::broken::Broken;
use super::compiled::Name;
use crate::system::gone;

/// Windows' own error for a process that finds no memory: one of those for which another process goes on.
pub(super) const NO_MEMORY: u32 = 0xc000_0017;
/// Windows' error where it can promise no more memory: a process ends with this for which the driver found none.
pub(super) const NONE_LEFT: u32 = 0xc000_012d;
const LOOK: Duration = Duration::from_millis(100);
/// With less than this to give (memory and page file), Windows soon refuses it to everybody.
const PROMISE: u64 = 2 << 30;
/// This much is a compiler that finds no end, however much the PC has: 4,000 of the engine's pipelines on 14 threads take 1.2 GB at the most.
const ENDLESS: u64 = 16 << 30;

/// Five times what compiling takes: where the PC has little left, this process is why. (A player's PC with 32 GB had 18 of them free. It stood still
/// before this process had half of the memory, which was the limit then.)
const RUNS_AWAY: u64 = 6 << 30;

/// Below this a compiler is at work and no more, whatever the PC has free: the same 1.2 GB.
const AT_WORK: u64 = 2 << 30;
/// What one large program may take of a driver that shares its memory with the processor ([`at_once`]).
const EACH: u64 = 2 << 30;

/// `0`: as many pipelines are compiled at once as there are threads, whatever that takes of the memory.
pub(super) const ROOM: &str = "LEONIDA_NATIVE_RENDER_COMPILE_ROOM";

/// Whether a pipeline could not be made (`why`) because the driver found no memory for it.
pub(super) fn says_none_left(why: &str) -> bool {
    // (E_OUTOFMEMORY, as an error of Windows' ends in its code.)
    why.contains("(0x8007000E)")
}

/// Whether a pipeline begun at `began` could not be made (`why`) for want of memory, and the PC did lack it. (Older drivers of NVIDIA's say "no memory" of 32
/// programs at every start, with enough of it.) In play the PC is looked at once a second alone, so what was seen shortly before counts as well.
pub(super) fn found_none(why: &str, began: Instant) -> bool {
    says_none_left(why) && was_short(began.checked_sub(2 * LOOK_IN_PLAY).unwrap_or(began))
}

/// When [`watch`] or [`guard`] saw last that the PC had next to nothing left ([`Memory::has_nothing`]).
static SHORT: Mutex<Option<Instant>> = Mutex::new(None);

/// One look at the PC's memory, for [`was_short`].
fn note(now: &Memory) {
    if now.has_nothing() {
        *SHORT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }
}

/// Whether the PC had next to nothing left at some time since `since`. (A driver may say "no memory" of a pipeline its compiler merely failed on. And what did fail
/// for want of memory has given its own back by the time it says so: how it is now is not enough.)
pub(super) fn was_short(since: Instant) -> bool {
    was_short_by(since, *SHORT.lock().unwrap_or_else(PoisonError::into_inner), Memory::now())
}

/// The same, by when it was last `seen` so and by what it has now.
pub(super) fn was_short_by(since: Instant, seen: Option<Instant>, now: Option<Memory>) -> bool {
    now.is_none_or(|now| now.has_nothing()) || seen.is_some_and(|at| at >= since)
}

pub(super) fn sees_to_room() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var(ROOM).map_or(true, |v| v.trim() != "0"))
}

/// So many of `threads` compile at once on a card inside the processor, in a PC with `all` bytes. The largest programs come first, all threads begin
/// with one, and nobody sees what they take before they have it. (An Intel Arc inside a processor, driver 31.0.101.5007: 20 threads had 16 GB of a
/// PC's 40 with 13 pipelines made.)
pub(super) fn at_once(threads: usize, all: u64) -> usize {
    threads.min(((all / 2).min(ENDLESS) / EACH) as usize).max(1)
}

/// In play: how often to look, how long a program takes that the driver is never done with (the longest of 1,043 that players' draws waited for was
/// there after 3.3 s), and how much has to have come meanwhile.
const LOOK_IN_PLAY: Duration = Duration::from_secs(1);
const NEVER_DONE: Duration = Duration::from_secs(60);
const MUCH: u64 = 4 << 30;

/// Bytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Memory {
    /// What this process alone has, in the PC's memory or put away.
    pub(super) own: u64,
    /// The PC's, all of it and what is free.
    pub(super) all: u64,
    pub(super) free: u64,
    /// What Windows can still give.
    pub(super) promise: u64,
}

impl Memory {
    pub(super) fn now() -> Option<Memory> {
        let now = Memory::asked();
        #[cfg(test)]
        let now = now.map(tests::as_told);
        now
    }

    fn asked() -> Option<Memory> {
        let mut own = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        // SAFETY: questions about this process and the system; both structures say how large they are.
        unsafe {
            if !K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut own).cast::<PROCESS_MEMORY_COUNTERS>(), own.cb).as_bool() {
                return None;
            }
            let mut all: MEMORYSTATUSEX = std::mem::zeroed();
            all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            let known = GlobalMemoryStatusEx(&mut all) != 0;
            // (What is held for the game counts as ours, and is there for it.)
            let held = crate::render::page_file::held();
            let own = (own.PrivateUsage as u64).saturating_sub(held);
            known.then_some(Memory { own, all: all.ullTotalPhys, free: all.ullAvailPhys, promise: all.ullAvailPageFile + held })
        }
    }

    /// What the PC has.
    pub(super) fn whole(&self) -> u64 {
        self.all
    }

    /// What the PC has free.
    pub(super) fn free(&self) -> u64 {
        self.free
    }

    /// This process has far more than it ever needs, or it has much and the PC is nearly full. (Where others alone fill
    /// it, an end of this one would not help for long.)
    pub(super) fn is_too_much(&self) -> bool {
        self.own >= ENDLESS || self.own >= (self.all / 2).min(RUNS_AWAY) && self.is_short()
    }

    /// The PC has little left, whoever has it.
    pub(super) fn is_short(&self) -> bool {
        self.free < self.all / 8 || self.promise < PROMISE
    }

    /// The PC has so little left that one pipeline may not find what it needs: 2 GiB, whatever the PC has in all, as in the other renderer.
    pub(super) fn has_nothing(&self) -> bool {
        self.free.min(self.promise) < PROMISE
    }

    /// One more pipeline would better wait until another is made: this process has half of what ends it ([`Self::is_too_much`]), or the PC has little
    /// left beside it.
    pub(super) fn is_tight(&self) -> bool {
        self.own >= (self.all / 4).min(ENDLESS / 2) || self.own >= AT_WORK && (self.free < self.all / 6 || self.promise < 2 * PROMISE)
    }

    /// So much has come to this process since `before`, over one program, that the PC is nearly full or soon will be.
    fn is_filling(&self, before: u64) -> bool {
        let came = self.own.saturating_sub(before);
        came >= ENDLESS || came >= MUCH && self.is_short()
    }
}

/// Lets a pipeline begin beside others only while there is room for it.
#[derive(Default)]
pub(super) struct Turn {
    /// So many are being made.
    now: AtomicUsize,
    /// Whoever holds it is the next.
    next: Mutex<()>,
}

/// One is being made for as long as this is there.
pub(super) struct Begun<'a>(&'a Turn);

impl Drop for Begun<'_> {
    fn drop(&mut self) {
        self.0.now.fetch_sub(1, Relaxed);
    }
}

impl Turn {
    /// Waits until it is `tight` no more or nothing else is being made. Nothing: nobody wants it any more (`over`).
    pub(super) fn begins(&self, tight: &dyn Fn() -> bool, over: &dyn Fn() -> bool) -> Option<Begun<'_>> {
        let _next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        while self.now.load(Relaxed) > 0 && tight() {
            if over() {
                return None;
            }
            std::thread::sleep(LOOK);
        }
        self.now.fetch_add(1, Relaxed);
        Some(Begun(self))
    }
}

/// What the driver is at in play, and what this process had when it began with that.
#[derive(Default)]
struct Since(Option<(Name, u64)>);

impl Since {
    /// One look: `at` is what the driver has been at for longest ([`Broken::longest`]). Whether that has to end.
    fn looks(&mut self, at: Option<(Name, Duration)>, now: Memory) -> bool {
        let Some((name, long)) = at else {
            self.0 = None;
            return false;
        };
        let before = self.0.filter(|(of, _)| *of == name).map_or(now.own, |(_, before)| before);
        self.0 = Some((name, before));
        long >= NEVER_DONE && now.is_filling(before)
    }
}

/// Looks on for as long as `of` is there. `ends` is called once, when one program fills the PC: with whether the next start will leave it out.
pub(super) fn guard<T: Send + Sync + 'static>(of: Weak<T>, broken: fn(&T) -> Option<&Broken>, ends: fn(bool)) {
    let look = move || {
        let mut since = Since::default();
        loop {
            std::thread::sleep(LOOK_IN_PLAY);
            let Some(all) = of.upgrade() else { return };
            let Some(broken) = broken(&all) else { return };
            let longest = broken.longest();
            let Some(now) = Memory::now() else { continue };
            note(&now);
            if !since.looks(longest.as_ref().map(|(name, _, long)| (*name, *long)), now) {
                continue;
            }
            let Some((name, programs, long)) = longest else { continue };
            let [own, all, free] = [now.own, now.all, now.free].map(|bytes| bytes >> 20);
            tracing::error!(
                "PC renderer: the driver's compiler has been at {name:032x} {programs} for {:.0} s and finds no end. This process has {own} MiB of this PC's \
                 {all} by now, {free} are free. The game ends before the PC stands still, and that pipeline is left out from the next start on",
                long.as_secs_f64()
            );
            return ends(broken.add(name, &programs));
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-memory".into()).spawn(look) {
        tracing::warn!("PC renderer: nobody looks at what compiling takes of the memory in play: {why}");
    }
}

/// From now on this process ends when `too_much` says so of its memory.
pub(super) fn watch(too_much: impl Fn(&Memory) -> bool + Send + 'static) {
    let look = move || {
        // SAFETY: this thread. (Its look is short, and has to come through where all others compile.)
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        loop {
            std::thread::sleep(LOOK);
            let Some(now) = Memory::now() else { continue };
            note(&now);
            if !too_much(&now) {
                continue;
            }
            let [own, all, free, promise] = [now.own, now.all, now.free, now.promise].map(|bytes| bytes >> 20);
            tracing::warn!(
                "PC renderer: the driver's compiler has taken {own} MiB of this PC's {all}, {free} are free and Windows can give {promise}: this process ends \
                 before the PC stands still"
            );
            gone(NO_MEMORY);
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-memory".into()).spawn(look) {
        tracing::warn!("PC renderer: nobody looks at what compiling takes of the memory: {why}");
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// With this a process of the tests finds its PC nearly full as often as [`watch`] looks, and at no other time.
    pub(in crate::render) const FULL: &str = "LEONIDA_NATIVE_TEST_FULL";

    /// Held by a test that says whether this PC was short, which counts for the whole process.
    pub(in crate::render) static ALONE: Mutex<()> = Mutex::new(());

    /// As if this PC had never been short.
    pub(in crate::render) fn never_short() {
        *SHORT.lock().unwrap() = None;
    }

    /// As if this PC had been looked at just now, and had next to nothing.
    pub(in crate::render) fn has_nothing_now() {
        note(&Memory { own: 0, all: 1, free: 0, promise: 0 });
    }

    pub(super) fn as_told(now: Memory) -> Memory {
        let watches = std::thread::current().name() == Some("pc-memory");
        if watches && std::env::var_os(FULL).is_some_and(|v| !v.is_empty()) { Memory { free: 0, ..now } } else { now }
    }

    /// In play somebody looks as well, and that the PC was short is remembered: in a process of its own, whose PC is nearly full whenever that one looks.
    #[test]
    fn a_shortage_in_play_is_remembered() {
        struct Plays(Broken);
        if std::env::var_os(FULL).is_none() {
            let mut again = std::process::Command::new(std::env::current_exe().unwrap());
            let ran = again.args(["--exact", "render::filling::tests::a_shortage_in_play_is_remembered", "--nocapture"]).env(FULL, "1").output().unwrap();
            let said = String::from_utf8_lossy(&ran.stdout);
            return assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
        }
        let at = std::env::temp_dir().join(format!("leonida_native_pc_short_{}", std::process::id()));
        let plays = std::sync::Arc::new(Plays(Broken::slow(&at, &[1])));
        let began = Instant::now();
        assert!(SHORT.lock().unwrap().is_none());
        guard(std::sync::Arc::downgrade(&plays), |plays| Some(&plays.0), |_| ());
        while SHORT.lock().unwrap().is_none() {
            assert!(began.elapsed() < Duration::from_secs(20), "nobody has seen it");
            std::thread::sleep(Duration::from_millis(50));
        }
        let none = "the card refuses it: ... (0x8007000E)";
        assert!(found_none(none, began) && !found_none("the card refuses it: ... (0x80070057)", began));
        // What was seen a second before counts; what was seen three before was another one's. (With nobody who looks any more.)
        drop(plays);
        std::thread::sleep(2 * LOOK_IN_PLAY);
        *SHORT.lock().unwrap() = Some(began);
        assert!(found_none(none, began + Duration::from_secs(1)) && !found_none(none, began + Duration::from_secs(3)));
    }

    #[test]
    fn it_ends_only_where_it_fills_the_pc_itself() {
        const GB: u64 = 1 << 30;
        let too_much = |own, free, promise| Memory { own: own * GB, all: 16 * GB, free: free * GB, promise: promise * GB }.is_too_much();
        assert!(too_much(12, 1, 8) && too_much(8, 1, 8));
        // There is room left, for the PC and in the page file.
        assert!(!too_much(12, 3, 8) && !too_much(9, 2, 2));
        // The page file is as good as full, whatever is free now.
        assert!(too_much(9, 4, 1));
        // Another program has it.
        assert!(!too_much(3, 1, 1) && !too_much(5, 0, 0));
        // It has its share of that: much more than compiling takes.
        assert!(too_much(6, 1, 20) && too_much(6, 9, 1) && !too_much(7, 2, 2));
        let half_taken = |own, free| Memory { own: own * GB, all: 32 * GB, free: free * GB, promise: 26 * GB }.is_too_much();
        assert!(half_taken(6, 3) && !half_taken(6, 4) && !half_taken(5, 1));
        // A PC with much more is not filled first.
        let large = |own| Memory { own: own * GB, all: 128 * GB, free: 90 * GB, promise: 100 * GB }.is_too_much();
        assert!(large(16) && !large(15));
    }

    #[test]
    fn it_waits_long_before_it_ends() {
        const GB: u64 = 1 << 30;
        let has = |own, all, free, promise| Memory { own: own * GB, all: all * GB, free: free * GB, promise: promise * GB };
        // What compiling takes elsewhere is never a reason, however full the PC is.
        assert!(!has(1, 16, 0, 1).is_tight() && !has(1, 128, 90, 100).is_tight());
        assert!(has(4, 16, 9, 20).is_tight() && !has(3, 16, 9, 20).is_tight());
        assert!(has(8, 64, 40, 60).is_tight() && !has(7, 64, 40, 60).is_tight());
        assert!(has(2, 16, 2, 20).is_tight() && has(2, 16, 9, 3).is_tight());
        for all in [16, 32, 128] {
            for own in 0..=all {
                let now = has(own, all, 0, 0);
                assert!(!now.is_too_much() || now.is_tight(), "{own} of {all}");
            }
        }
        assert_eq!([(20, 40), (20, 16), (20, 8), (3, 40), (1, 1)].map(|(threads, all)| at_once(threads, all * GB)), [8, 4, 2, 3, 1]);
    }

    #[test]
    fn one_at_a_time_goes_on_where_it_is_tight() {
        let turn = Turn::default();
        let (most, made) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let make = |tight: bool| {
            let begun = turn.begins(&|| tight, &|| false).unwrap();
            most.fetch_max(turn.now.load(Relaxed), Relaxed);
            std::thread::sleep(Duration::from_millis(5));
            made.fetch_add(1, Relaxed);
            drop(begun);
        };
        std::thread::scope(|s| (0..4).for_each(|_| drop(s.spawn(|| make(true)))));
        assert_eq!((most.load(Relaxed), made.load(Relaxed), turn.now.load(Relaxed)), (1, 4, 0));
        // With room nobody waits; and nobody does once it is over.
        let two = [(); 2].map(|()| turn.begins(&|| false, &|| false).unwrap());
        assert!(turn.begins(&|| true, &|| true).is_none() && turn.now.load(Relaxed) == 2);
        drop(two);
        assert!(turn.begins(&|| true, &|| true).is_some(), "alone it can always begin");
    }

    /// In play: neither a long compile alone nor a game that grows is a reason, and what the game had before does not count.
    #[test]
    fn in_play_only_a_program_without_an_end_that_fills_the_pc_counts() {
        const GB: u64 = 1 << 30;
        let has = |own, free| Memory { own: own * GB, all: 32 * GB, free: free * GB, promise: 20 * GB };
        let at = |name, seconds| Some((name, Duration::from_secs(seconds)));
        let mut since = Since::default();
        assert!(!since.looks(None, has(9, 1)) && !since.looks(at(5, 1), has(10, 20)));
        assert!(!since.looks(at(5, 59), has(25, 1)), "it may still come to an end");
        assert!(!since.looks(at(5, 61), has(13, 1)) && !since.looks(at(5, 61), has(20, 5)));
        assert!(since.looks(at(5, 61), has(14, 3)));
        // Another one has it in front now: what came before that is not its doing.
        assert!(!since.looks(at(6, 61), has(20, 1)) && !since.looks(at(6, 62), has(23, 1)) && since.looks(at(6, 63), has(24, 1)));
        // Nothing is being compiled, and then the first one again.
        assert!(!since.looks(None, has(30, 1)) && !since.looks(at(6, 70), has(30, 1)));
        // On a PC with much more it does not wait until that is full.
        let large = |own| Memory { own: own * GB, all: 128 * GB, free: 90 * GB, promise: 100 * GB };
        let mut since = Since::default();
        assert!(!since.looks(at(7, 1), large(10)) && !since.looks(at(7, 90), large(25)) && since.looks(at(7, 99), large(26)));
    }

    #[test]
    fn it_knows_its_own() {
        let before = Memory::now().unwrap();
        assert!(before.own > 0 && before.free <= before.all && before.all > 0 && before.promise > 0);
        // (Asked for and not touched: that counts, and costs the PC nothing.)
        let more = std::hint::black_box(Vec::<u8>::with_capacity(512 << 20));
        assert!(Memory::now().unwrap().own >= before.own + (256 << 20));
        drop(more);
    }
}
