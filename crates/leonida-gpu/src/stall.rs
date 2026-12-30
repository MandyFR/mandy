//! What our threads are waiting for when the title stops making frames.
//!
//! Each thread that waits at one of our locks or conditions notes what it
//! waits for in a slot of its own ([`doing`]: a word, an address or number,
//! and since when), and puts back what it noted before when the wait ends.
//! The noting is a few atomic stores, made only where a thread is about to
//! block (a lock found held, a condition waited on), so it costs nothing
//! on the paths that do not wait.
//!
//! A thread of ours ([`start`]) looks at the frame count once a second.
//! When no frame has begun for `LEONIDA_STALL_S` seconds (20 by default; 0
//! turns it off) it says, once per stall, every slot that is not idle: the
//! thread (its id and name), what it waits for, where, and for how long;
//! and the state of the locks it can look at without waiting (the guards'
//! and the journal's: held or free, and the thread that last took each).
//! One run stopped for 4 min 30 s with nothing said; this says who waits for
//! whom. A shorter one gets a single line ([`freeze`]), a wait of a tenth of a
//! second for a lock the frame needs another ([`held`]), and from the first
//! report on the device is asked whether it is still there ([`lost`]). A card
//! that has not answered for a second and a half is said with what it was given
//! ([`Unanswered`]): after two Windows resets it, and there may be nobody left
//! to say it.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};

pub(crate) mod feed;
mod freeze;
mod frozen;
pub mod held;

pub use frozen::no_ghost;

/// What a thread is doing, as noted in its slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub(crate) enum Doing {
    /// Nothing noted (running, or never waited).
    Nothing = 0,
    /// A kept thread with nothing to do (`crate::shadow`'s wide refresh).
    Idle,
    /// Waiting for the guards' lock (`crate::watch`).
    GuardsLock,
    /// Waiting for the write-watch journal's lock.
    JournalLock,
    /// Waiting to read title memory in place while the runtime changes its
    /// mapping (argument: the address).
    ReadingWait,
    /// The runtime waiting to change title memory's mapping until reads in
    /// place end (argument: the address).
    ChangeWait,
    /// Our handler of a write to a guarded block (argument: the address).
    Handler,
    /// Waiting for the card (a fence).
    CardWait,
    /// Waiting for the line of submissions sent ahead to move (a flight
    /// landed, joined, or the relay moved).
    LineWait,
    /// Waiting for the other threads' jobs of a wide refresh.
    WideWait,
    /// Waiting for a pipeline another thread makes.
    PipelineWait,
    /// Making a pipeline on this thread (a draw or dispatch waits for it).
    PipelineMake,
    /// In a call of the card's driver that takes work or memory ([`in_driver`]).
    DriverCall,
    /// Waiting for the mip handles' lock, the texture registry's, or that of
    /// the storage reads ([`held`]).
    HandlesLock,
    TexturesLock,
    ReadsLock,
}

impl Doing {
    fn from(n: u32) -> Doing {
        const ALL: [Doing; 16] = [
            Doing::Nothing,
            Doing::Idle,
            Doing::GuardsLock,
            Doing::JournalLock,
            Doing::ReadingWait,
            Doing::ChangeWait,
            Doing::Handler,
            Doing::CardWait,
            Doing::LineWait,
            Doing::WideWait,
            Doing::PipelineWait,
            Doing::PipelineMake,
            Doing::DriverCall,
            Doing::HandlesLock,
            Doing::TexturesLock,
            Doing::ReadsLock,
        ];
        ALL.get(n as usize).copied().unwrap_or(Doing::Nothing)
    }
}

/// Threads with a slot at most; later ones note nothing.
const SLOTS: usize = 256;

/// A cache line of its own: only its thread writes it, and a slot shared
/// a line with two others before (each store of one thread took the line
/// from the others).
#[repr(align(64))]
struct Slot {
    /// The thread's id (0: free).
    thread: AtomicU32,
    what: AtomicU32,
    arg: AtomicU64,
    /// Milliseconds since the process's clock began, as [`COARSE`] had it.
    since: AtomicU64,
    /// How many times the three were written, twice each ([`Slot::set`]).
    written: AtomicU32,
    /// Notes made ([`doing`]) and locks taken ([`took`]) by the thread
    /// (diagnostics; only the thread itself counts, with a plain store).
    #[cfg(feature = "diagnostics")]
    counts: [AtomicU64; 2],
}

impl Slot {
    const fn free() -> Slot {
        Slot {
            thread: AtomicU32::new(0),
            what: AtomicU32::new(0),
            arg: AtomicU64::new(0),
            since: AtomicU64::new(0),
            written: AtomicU32::new(0),
            #[cfg(feature = "diagnostics")]
            counts: [const { AtomicU64::new(0) }; 2],
        }
    }
}

static SLOT: [Slot; SLOTS] = [const { Slot::free() }; SLOTS];

/// The process's clock in milliseconds ([`now_ms`]) as the thread that
/// watches for stalls last read it (every 100 ms): what a note stores,
/// with no clock read of its own. One run: 8,346 notes and 26,239 locks
/// taken a frame, each with a read of the clock.
static COARSE: AtomicU64 = AtomicU64::new(0);

/// [`COARSE`], or the clock itself while nothing keeps it (the watching
/// thread not started, or `LEONIDA_STALL_S=0`).
fn coarse() -> u64 {
    match COARSE.load(Relaxed) {
        0 => now_ms(),
        at => at,
    }
}
static TAKEN: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// This thread's slot (`u32::MAX`: none yet; `SLOTS`: none left).
    static MINE: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) };
}

impl Slot {
    /// What the thread does and since when, of one note. `None`: the thread notes anew right now, so nothing stands. (By the count of what was
    /// written: a whole call can begin and end between two looks, and leave the time that stood there before it. It then had the time of a slot
    /// nobody noted in yet, a call that has stood since the process began.)
    fn note(&self) -> Option<(u32, u64)> {
        let written = self.written.load(Acquire);
        let note = (self.what.load(Relaxed), self.since.load(Relaxed));
        std::sync::atomic::fence(Acquire);
        (written % 2 == 0 && self.written.load(Relaxed) == written).then_some(note)
    }

    /// Notes all three, by the slot's own thread alone: the count is odd while it does.
    fn set(&self, what: u32, arg: u64, since: u64) {
        let written = self.written.load(Relaxed);
        self.written.store(written.wrapping_add(1), Relaxed);
        std::sync::atomic::fence(Release);
        self.since.store(since, Relaxed);
        self.arg.store(arg, Relaxed);
        self.what.store(what, Release);
        self.written.store(written.wrapping_add(2), Release);
    }
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn thread_id() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

fn slot() -> Option<&'static Slot> {
    let i = MINE.try_with(|m| {
        if m.get() == u32::MAX {
            let i = TAKEN.fetch_add(1, Relaxed).min(SLOTS as u32);
            if (i as usize) < SLOTS {
                SLOT[i as usize].thread.store(thread_id(), Relaxed);
            }
            m.set(i);
        }
        m.get()
    });
    i.ok().and_then(|i| SLOT.get(i as usize))
}

/// What [`doing`] returns: puts the slot back as it was when dropped.
pub(crate) struct Noted {
    before: Option<(u32, u64, u64)>,
    /// The profiler's zone of it (`leonida_tracy`).
    #[allow(dead_code)]
    zone: leonida_tracy::Zone,
    #[allow(dead_code)]
    work: crate::phasework::Work,
}

/// The profiler's zone of `what`.
fn zone(what: Doing) -> leonida_tracy::Zone {
    use leonida_tracy::location as at;
    if !leonida_tracy::connected() {
        return leonida_tracy::Zone::off();
    }
    leonida_tracy::Zone::at(match what {
        Doing::Nothing => return leonida_tracy::Zone::off(),
        Doing::Idle => at!("idle"),
        Doing::GuardsLock => at!("wait: the guards' lock"),
        Doing::JournalLock => at!("wait: the write-watch journal's lock"),
        Doing::ReadingWait => at!("wait: reading in place while the mapping changes"),
        Doing::ChangeWait => at!("wait: a mapping change until reads in place end"),
        Doing::Handler => at!("guard fault: a write to a guarded block"),
        Doing::CardWait => at!("wait: the card (a fence)"),
        Doing::LineWait => at!("wait: the line of flights"),
        Doing::WideWait => at!("wait: the other threads' refresh jobs"),
        Doing::PipelineWait => at!("pipeline: wait for another thread's"),
        Doing::PipelineMake => at!("pipeline: make here"),
        Doing::DriverCall => at!("host call: the card's driver"),
        Doing::HandlesLock => at!("wait: the mip handles' lock"),
        Doing::TexturesLock => at!("wait: the texture registry's lock"),
        Doing::ReadsLock => at!("wait: the storage reads' lock"),
    })
}

impl Drop for Noted {
    fn drop(&mut self) {
        put_back(self.before);
    }
}

/// This thread's slot has again what it had `before`.
fn put_back(before: Option<(u32, u64, u64)>) {
    if let (Some((what, arg, since)), Some(s)) = (before, slot()) {
        s.set(what, arg, since);
    }
}

/// What [`in_driver`] returns: puts the slot back as it was when dropped.
#[must_use]
pub(crate) struct InDriver(Option<(u32, u64, u64)>);

impl Drop for InDriver {
    fn drop(&mut self) {
        put_back(self.0);
    }
}

/// Notes that this thread is in a call of the card's driver that takes work or
/// memory, until what this returns is dropped: such a call can stand for seconds
/// while the driver makes room on the card ([`feed`]). As [`doing`], without the
/// profiler's zone and the count of a wait: the callers have theirs.
pub(crate) fn in_driver() -> InDriver {
    let Some(s) = slot() else { return InDriver(None) };
    let before = (s.what.load(Relaxed), s.arg.load(Relaxed), s.since.load(Relaxed));
    s.set(Doing::DriverCall as u32, 0, coarse());
    InDriver(Some(before))
}

/// Notes in this thread's slot that it is doing `what` (at `arg`) until
/// what this returns is dropped: plain stores into the thread's own cache
/// line, the time from [`COARSE`].
pub(crate) fn doing(what: Doing, arg: u64) -> Noted {
    let zone = zone(what);
    let work = crate::phasework::enter(crate::phasework::Kind::Wait);
    let Some(s) = slot() else {
        return Noted { before: None, zone, work };
    };
    #[cfg(feature = "diagnostics")]
    s.counts[0].store(s.counts[0].load(Relaxed) + 1, Relaxed);
    let before = (s.what.load(Relaxed), s.arg.load(Relaxed), s.since.load(Relaxed));
    s.set(what as u32, arg, coarse());
    Noted { before: Some(before), zone, work }
}

/// Diagnostics: notes made ([`doing`]) and locks taken ([`took`]) since
/// the last call, all threads: summed from the slots.
#[cfg(feature = "diagnostics")]
pub(crate) fn notes() -> [u64; 2] {
    static LAST: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let taken = (TAKEN.load(Relaxed) as usize).min(SLOTS);
    std::array::from_fn(|i| {
        let all: u64 = SLOT[..taken].iter().map(|s| s.counts[i].load(Relaxed)).sum();
        all.saturating_sub(LAST[i].swap(all, Relaxed))
    })
}

/// The thread that last took a lock of [`crate::watch`] (0 the guards', 1
/// the journal's), and when ([`COARSE`]).
pub(crate) static TAKER: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];

/// This thread took lock `which` of [`TAKER`]. Stored only where it
/// changes: a thread that takes the lock again and again within the same
/// tenth of a second reads the line and leaves it shared.
pub(crate) fn took(which: usize) {
    #[cfg(feature = "diagnostics")]
    if let Some(s) = slot() {
        s.counts[1].store(s.counts[1].load(Relaxed) + 1, Relaxed);
    }
    let (thread, at) = (u64::from(thread_id()), coarse());
    if TAKER[which][0].load(Relaxed) != thread {
        TAKER[which][0].store(thread, Relaxed);
    }
    if TAKER[which][1].load(Relaxed) != at {
        TAKER[which][1].store(at, Relaxed);
    }
}

/// The seconds without a new frame after which the stall is said
/// (`LEONIDA_STALL_S`, 20 by default; 0: never).
fn after_s() -> u64 {
    static S: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *S.get_or_init(|| parse_stall_s(std::env::var("LEONIDA_STALL_S").ok().as_deref()))
}

/// `LEONIDA_STALL_S`'s value in seconds, 20 when unset or not a number.
/// Trimmed like the other env numbers: `set LEONIDA_STALL_S=0 && ...` in
/// cmd keeps the space, and a padded `0` must still turn the watcher off.
fn parse_stall_s(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(20)
}

/// The seconds the longest wait for the card under way has stood, from 5 s on: for the report of a crash, which may
/// neither lock nor wait. A title that waits on the card ends itself after some 30 s, and its report said nothing of
/// the card. Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub fn card_wait() -> Option<u64> {
    card_wait_in(&SLOT[..(TAKEN.load(Relaxed) as usize).min(SLOTS)], now_ms())
}

fn card_wait_in(slots: &[Slot], now: u64) -> Option<u64> {
    longest_in(slots, now, &[Doing::CardWait])
}

/// Whether the card, or its driver in a call of ours, has held a thread for five seconds: what the player is told of
/// ([`frozen`]). The driver too, as the title's watchdog is fed for that ([`feed`]): the picture stood for two minutes
/// and a half where the title had ended after 30 s, with nothing said.
fn card_holds(slots: &[Slot], now: u64) -> bool {
    longest_in(slots, now, &[Doing::CardWait, Doing::DriverCall]).is_some()
}

/// Whether a frame that began `ms` ago, five seconds or more, stands for a pipeline now: one after the other, each may
/// take less.
fn shaders_hold(slots: &[Slot], ms: u64) -> bool {
    let making = |s: &Slot| [Doing::PipelineWait, Doing::PipelineMake].iter().any(|&w| s.what.load(Relaxed) == w as u32);
    ms >= 5_000 && slots.iter().any(making)
}

/// The seconds the longest of `what` under way has stood at `now`, from 5 s on.
fn longest_in(slots: &[Slot], now: u64, what: &[Doing]) -> Option<u64> {
    longest_ms(slots, now, what).map(|ms| ms / 1000).filter(|&s| s >= 5)
}

/// The same in ms, whatever it is; `None` where nothing of `what` is under way.
fn longest_ms(slots: &[Slot], now: u64, what: &[Doing]) -> Option<u64> {
    let stand = slots.iter().filter_map(Slot::note).filter(|note| what.iter().any(|&w| note.0 == w as u32));
    stand.map(|(_, since)| now.saturating_sub(since)).max()
}

/// A wait for the card this long is said with what the card was given ([`crate::host::removal::say_standing`]): before the
/// two seconds after which Windows resets it.
const UNANSWERED_MS: u64 = 1_500;
/// Between two such reports, and how many a run has: some thirty lines each.
const UNANSWERED_EVERY_MS: u64 = 60_000;
const UNANSWERED_MOST: u32 = 12;
/// From when on, in ms without a new frame, the device's fences are looked at. (Only them: the driver, which can stand once
/// the device is lost, is not asked before the first report.)
const FENCES_MS: u64 = 2_000;

/// The waits for the card that were said.
#[derive(Default)]
struct Unanswered {
    last: Option<u64>,
    said: u32,
}

impl Unanswered {
    /// Whether a wait for the card of `waited` ms, in a frame begun `ms` ago, is to be said at `now`.
    fn due(&mut self, now: u64, ms: u64, waited: Option<u64>) -> bool {
        let long = ms >= UNANSWERED_MS && waited.is_some_and(|waited| waited >= UNANSWERED_MS);
        if !long || self.said >= UNANSWERED_MOST || self.last.is_some_and(|last| now.saturating_sub(last) < UNANSWERED_EVERY_MS) {
            return false;
        }
        (self.last, self.said) = (Some(now), self.said + 1);
        true
    }
}

/// Whether the device is asked now if it is still there, `s` seconds into a frame that does not end, a report of which
/// is due after `report` seconds, the device last asked at `asked`: once a second from the first report on, and before
/// it, for a log that stands would keep this thread. The loss can show only later, and the title ends the run itself
/// after some 30 s, with a report that knows nothing of it.
fn ask_the_device(report: u64, s: u64, asked: u64) -> bool {
    s >= report && s > asked
}

/// Ends the run as the card's failure it is, if the device is lost: no other thread may find it, all of them held
/// inside the driver. Never makes the device to ask it. Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn lost(s: u64, frame: u64) {
    let Some(host) = crate::host::host_if_initialized() else { return };
    if crate::host::removal::gone(host) {
        crate::host::removal::fail_in_flight(format!(
            "host GPU device removed while no frame began for {s} s (frame {frame}), submissions started {}, finished {}",
            crate::host::started(),
            crate::host::finished()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crash_report_has_the_longest_wait_for_the_card_from_five_seconds_on() {
        let slots = [Slot::free(), Slot::free(), Slot::free()];
        let note = |i: usize, what: Doing, since: u64| {
            slots[i].what.store(what as u32, Relaxed);
            slots[i].since.store(since, Relaxed);
        };
        assert_eq!(card_wait_in(&slots, 90_000), None);
        note(0, Doing::PipelineWait, 1_000);
        note(1, Doing::CardWait, 85_100);
        assert_eq!(card_wait_in(&slots, 90_000), None, "4.9 s, and a pipeline's");
        note(2, Doing::CardWait, 63_000);
        assert_eq!(card_wait_in(&slots, 90_000), Some(27));
        note(2, Doing::Nothing, 0);
        assert_eq!(card_wait_in(&slots, 90_100), Some(5));
        // The clock a note takes is a tenth of a second behind, never ahead by more.
        note(1, Doing::CardWait, 90_200);
        assert_eq!(card_wait_in(&slots, 90_100), None);
        // The player is told of a call that stands in the driver too; the report's line is of the card alone.
        assert!(!card_holds(&slots, 90_100));
        note(2, Doing::DriverCall, 85_100);
        assert!(card_holds(&slots, 90_100) && !card_holds(&slots, 90_099));
        assert_eq!(card_wait_in(&slots, 90_100), None);
        note(2, Doing::PipelineMake, 1_000);
        assert!(!card_holds(&slots, 90_100), "a long pipeline is no card that stands");
        assert!(shaders_hold(&slots, 5_000) && !shaders_hold(&slots, 4_999));
        assert!(!shaders_hold(&[Slot::free()], 60_000));
    }

    #[test]
    fn a_card_that_does_not_answer_is_said_before_windows_resets_it_and_not_at_every_look() {
        let mut card = Unanswered::default();
        // A frame that waits for something else, and one that waits for the card a moment.
        assert!(!card.due(10_000, 9_000, None) && !card.due(10_000, 9_000, Some(1_400)));
        // A wait noted long ago, as a thread that sleeps on a fence between two frames has it.
        assert!(!card.due(10_000, 100, Some(60_000)));
        // Ten looks a second: said once, under two seconds.
        let said: Vec<u64> = (0..300).map(|n| n * 100).filter(|&ms| card.due(10_000 + ms, ms, Some(ms))).collect();
        assert_eq!(said, [1_500]);
        assert!(!card.due(45_000, 2_000, Some(2_000)), "another one of the same minute");
        assert!(card.due(80_000, 2_000, Some(2_000)));
        let mut rest = 0;
        for minute in 2..100u64 {
            rest += u32::from(card.due(minute * 80_000, 2_000, Some(2_000)));
        }
        assert_eq!(rest + 2, UNANSWERED_MOST);
    }

    /// In a process of its own, its device taken away: the stall thread's look and a thread whose copy is refused find it
    /// at the same moment, one of them reports it, once, with the reason the system gives. (The layer's host is on the
    /// software adapter for it; with `LEONIDA_TEST_LOSES_THE_CARD=1` on the card.)
    #[test]
    #[ignore = "removes the device of a process of its own"]
    fn a_lost_device_is_reported_once_from_a_stall() {
        use crate::cardwrite::tests::{loses_the_real_one, software_adapter, take_away};
        const CHILD: &str = "LEONIDA_TEST_LOST_DEVICE";
        if !loses_the_real_one() && software_adapter().is_none() {
            return;
        }
        if std::env::var_os(CHILD).is_some() {
            crate::host::on_failure(|what| {
                eprintln!("reported: {what}");
                std::process::exit(41)
            });
            crate::ending::prepare(|what| eprintln!("noted: {what}"));
            lost(20, 7);
            crate::host::ON_SOFTWARE.store(!loses_the_real_one(), std::sync::atomic::Ordering::Relaxed);
            let host = crate::host::host().expect("a D3D12 device");
            lost(21, 7);
            eprintln!("still there");
            // (This process's own device, which nothing else uses.)
            take_away(&host.device);
            let copy = std::thread::spawn(|| crate::host::fail(format_args!("a copy could not be sent")));
            lost(22, 7);
            let _ = copy.join();
            unreachable!("the run goes on without its device");
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "stall::tests::a_lost_device_is_reported_once_from_a_stall", "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        println!("{said}");
        assert_eq!(out.status.code(), Some(41), "{said}");
        for (what, times) in [("still there", 1), ("noted: ", 1), ("reported: ", 1), ("; device removed: ", 1)] {
            assert_eq!(said.matches(what).count(), times, "{what}: {said}");
        }
        assert!(said.find("still there") < said.find("noted: ") && said.find("noted: ") < said.find("reported: "), "{said}");
    }

    #[test]
    fn the_device_is_asked_each_second_between_the_first_report_and_the_titles_own_end() {
        // The watching thread's looks, ten a second, with the first report at 20 s and the title's end at 30.
        let (mut asked, mut at) = (0, Vec::new());
        for look in 0..=300 {
            let s = look / 10;
            if ask_the_device(20, s, asked) {
                asked = s;
                at.push(s);
            }
        }
        assert_eq!(at, (20..=30).collect::<Vec<_>>());
    }

    #[test]
    fn parse_stall_s_reads_a_padded_number_and_defaults_to_20() {
        assert_eq!(parse_stall_s(None), 20);
        assert_eq!(parse_stall_s(Some("30")), 30);
        assert_eq!(parse_stall_s(Some(" 30 ")), 30);
        assert_eq!(parse_stall_s(Some("0 ")), 0); // padded 0 still disables: start() checks == 0
        assert_eq!(parse_stall_s(Some("soon")), 20);
        assert_eq!(parse_stall_s(Some("-1")), 20);
    }
}

/// Starts the thread that watches for stalls, once.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if after_s() == 0 {
        return;
    }
    ONCE.call_once(|| {
        crate::outside::start();
        COARSE.store(now_ms(), Relaxed);
        let _ = std::thread::Builder::new().name("leonida-stall".into()).spawn(|| {
            let mut frame = crate::frame::current();
            let mut since = std::time::Instant::now();
            // Said at the time, and once more at three times it (what
            // moved between the two tells a slow wait from a stuck one).
            let mut said = 0;
            // The second of the stall the device was last asked at.
            let mut asked = 0;
            let mut freeze = freeze::Freeze::default();
            let mut frozen = frozen::Frozen::default();
            let mut held = held::Waits::default();
            let mut unanswered = Unanswered::default();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                COARSE.store(now_ms(), Relaxed);
                crate::host::tick();
                if let Some(text) = NOTICES.get().and_then(|take| take()) {
                    tracing::warn!("{text}");
                }
                held.look();
                crate::outside::say_due();
                let now = crate::frame::current();
                let ms = since.elapsed().as_millis() as u64;
                let slots = &SLOT[..(TAKEN.load(Relaxed) as usize).min(SLOTS)];
                let why = || frozen::Why::of(card_holds(slots, now_ms()), shaders_hold(slots, ms));
                frozen.look((now == frame).then(why).flatten());
                if now != frame {
                    if let Some(line) = freeze.ended(frame, ms) {
                        tracing::warn!("{line}");
                    }
                    (frame, since, said, asked) = (now, std::time::Instant::now(), 0, 0);
                    continue;
                }
                freeze.look(ms);
                let s = ms / 1000;
                let waited = longest_ms(slots, now_ms(), &[Doing::CardWait]);
                if unanswered.due(now_ms(), ms, waited) {
                    crate::host::removal::say_standing(waited.unwrap_or_default());
                }
                if ms >= FENCES_MS && crate::host::removal::known() {
                    lost(s, frame);
                }
                if ask_the_device(after_s(), s, asked) {
                    asked = s;
                    lost(s, frame);
                }
                if (said == 0 && s >= after_s()) || (said == 1 && s >= 3 * after_s()) {
                    said += 1;
                    say(&format!("no frame begun for {s} s (frame {frame})"));
                    tracing::warn!("{}", freeze.lasts(frame, ms));
                    if said == 2 {
                        stacks("still no frame");
                    }
                }
            }
        });
    });
}

/// What prints every thread's stack (`leonida_loader::dump_stacks`,
/// [`stacks_with`]).
static STACKS: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// What has something to say now and then, and may not where it finds out ([`notices_from`]).
static NOTICES: std::sync::OnceLock<fn() -> Option<String>> = std::sync::OnceLock::new();

/// Keeps `take`, asked at each look of the stall thread.
pub(crate) fn notices_from(take: fn() -> Option<String>) {
    let _ = NOTICES.set(take);
}

/// Keeps `dump` for [`stacks`].
pub(crate) fn stacks_with(dump: fn()) {
    let _ = STACKS.set(dump);
}

/// Every thread's stack, once per run: where each thread waits during a
/// stall (at a lock of ours, the title's, or in the system). At the second
/// report of a stall, three times `LEONIDA_STALL_S` without a frame: a
/// title that has stopped for good says nothing else, and no debugger
/// attaches from outside under Proton. `LEONIDA_STACKS` (diagnostics
/// builds) prints them at set times instead.
fn stacks(why: &str) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(dump) = STACKS.get() else { return };
    if DONE.swap(true, Relaxed) {
        return;
    }
    tracing::warn!("stall: {why}; every thread's stack follows (said once)");
    dump();
}

/// The name a thread was given (`SetThreadDescription`), if any.
pub(crate) fn name_of(thread: u32) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    // SAFETY: a handle opened and closed here; the description is the
    // system's string, freed with `LocalFree`.
    unsafe {
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, thread);
        if handle.is_null() {
            return String::new();
        }
        let mut text: *mut u16 = std::ptr::null_mut();
        let ok = GetThreadDescription(handle, &mut text) >= 0 && !text.is_null();
        let mut name = String::new();
        if ok {
            let mut n = 0;
            while *text.add(n) != 0 && n < 256 {
                n += 1;
            }
            name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            windows_sys::Win32::Foundation::LocalFree(text.cast());
        }
        CloseHandle(handle);
        name
    }
}

/// Says what every thread with a slot is waiting for, and the locks'
/// state, under `why`.
pub(crate) fn say(why: &str) {
    let now = now_ms();
    let taken = (TAKEN.load(Relaxed) as usize).min(SLOTS);
    let mut lines = Vec::new();
    let mut idle = 0;
    for s in &SLOT[..taken] {
        let what = Doing::from(s.what.load(Relaxed));
        match what {
            Doing::Nothing => continue,
            Doing::Idle => {
                idle += 1;
                continue;
            }
            _ => {}
        }
        let thread = s.thread.load(Relaxed);
        let arg = s.arg.load(Relaxed);
        let at = format!("at {arg:#x}");
        lines.push(format!(
            "thread {thread} \"{}\": {what:?} {at} for {} ms",
            name_of(thread),
            now.saturating_sub(s.since.load(Relaxed))
        ));
    }
    // What waiting queues hold: a title thread may wait for a fence whose
    // signal a queue holds behind a wait (`crate::queue::held_report`).
    let queues = crate::queue::held_report();
    let locks = crate::watch::locks_state();
    let taker = |w: usize| {
        let (t, at) = (TAKER[w][0].load(Relaxed), TAKER[w][1].load(Relaxed));
        format!("last taken by thread {t} \"{}\" {} ms ago", name_of(t as u32), now.saturating_sub(at))
    };
    let head = format!(
        "stall: {why}; {}; {} threads of ours noted a wait ({idle} more idle); guards' lock {} ({}), journal's {} ({}); {}",
        crate::host::submitting_now(),
        lines.len(),
        if locks.0 { "held" } else { "free" },
        taker(0),
        if locks.1 { "held" } else { "free" },
        taker(1),
        locks.2
    );
    // Into a file of its own first (`stalls.log` in `LEONIDA_DATA_DIR`):
    // if what stopped the title is the log itself (a writer that no
    // longer reads the output), the lines below never come out.
    if let Some(dir) = std::env::var_os("LEONIDA_DATA_DIR") {
        use std::io::Write;
        if let Ok(mut file) =
            std::fs::OpenOptions::new().create(true).append(true).open(std::path::Path::new(&dir).join("stalls.log"))
        {
            let _ = writeln!(file, "{head}");
            for line in lines.iter().chain(&queues) {
                let _ = writeln!(file, "  {line}");
            }
        }
    }
    tracing::warn!("{head}");
    for line in lines.iter().chain(&queues) {
        tracing::warn!("  stall: {line}");
    }
}
