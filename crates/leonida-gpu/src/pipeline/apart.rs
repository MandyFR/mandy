//! A pipeline is not made beside the first bind of another with a program in common (RTX 50 series).
//!
//! `super::first_bind` keeps two first binds apart, as NVIDIA's driver seems to finish a pipeline at its first bind and
//! pipelines with a shader in common can share an object of the driver's. A making asks the driver for that object too,
//! and nothing kept it from a first bind: a draw that fades in asked for its quad mask variant (the same mesh or vertex
//! program) and then bound its own pipeline for the first time, while a worker made the variant.
//!
//! Three things keep them apart where that can be, for pipelines with a program in common alone:
//!
//! - the variant is asked for later: once a list with the first bind of its base was sent and two more frames began
//!   ([`due`]). Until then the draw runs with its base, as it does while the variant is made. A fade begins nearly
//!   invisible, with draws that are left out while there is no variant (`crate::draw`, `faint_unmade`): the first of
//!   them binds the base all the same, with an empty draw ([`binds_ahead`]), or that bind would come some frames later,
//!   beside the making;
//! - a making waits for the first binds under way ([`Driver::making`]): the driver's call alone, from a compiled file
//!   as well;
//! - a first bind never waits for a making, which can take seconds. Its draw is left out where a draw may go without a
//!   pipeline of its own not made yet (`super::make::may_go_without`), for [`LEFT_OUT_MS`] at each making it meets and
//!   [`LEFT_OUT_IN_ALL_MS`] in all; every other goes through, beside the making: there the two still overlap. A
//!   variant that would meet a making is not used yet, for [`PUT_OFF_MS`] at most: its draws run with its base.
//!
//! By the time each call takes, NVIDIA's driver does a new pipeline's first use in two parts: at `SetPipelineState`, and
//! where the first list is sent that draws with it, an empty draw as well (RTX 3090 and 5070 Ti;
//! the test `where_a_pipelines_first_use_takes_its_time`). The sending is not kept apart from a making here; only the variant is,
//! which is asked for behind it.
//!
//! On for the RTX 50 series alone: every loss this may have to do with was on one of them, and the price, a thing that
//! comes in up to half a second late, is not one for the players of other cards to pay for a guess. Another NVIDIA card
//! can try it (`LEONIDA_PSO_MAKING_APART=1`).
//!
//! No loss of a card was shown to come from this: a precaution. The log says how often each happened ([`frame_begins`]).
//! `LEONIDA_PSO_MAKING_APART=0`: off. With `LEONIDA_DEFERRED_RECORD` the binds are made later, on threads of the
//! layer's, and are not covered.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use super::first_bind::{FirstBind, Sent};
use super::host::HostPipeline;
use super::make::Pending;

/// How long the draws of a new pipeline are left out for one making, in ms.
pub(super) const LEFT_OUT_MS: u64 = 250;

/// And in all, where it meets one making after another.
pub(super) const LEFT_OUT_IN_ALL_MS: u64 = 500;

/// What a longer time between two draws of it counts for.
pub(super) const AWAY_MS: u64 = 100;

/// How long a variant that is made is not used for the makings it would meet, in ms from the first: nothing is missing
/// meanwhile, but the thing is drawn whole.
pub(super) const PUT_OFF_MS: u64 = 2_000;

/// A variant is asked for so many frames behind the one in which the list with its base's first bind was sent: pipelines
/// with the same mesh or vertex program are often first drawn in the same frame.
const FRAMES_BEHIND: u64 = 2;

/// And after so long, in ms, where no such list was sent: the base seen for one frame, its list not sent, or not bound.
const NEVER_SENT_MS: u64 = 1_000;

/// The most a making waits for first binds: one takes far less, and nothing is to stand for good.
const MAKING_WAITS: Duration = Duration::from_secs(1);

/// A pipeline's programs, by the hashes of their containers (one or two; none past the second).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Programs([Option<u64>; 2]);

impl Programs {
    pub(super) fn of<'a>(hashes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut of = hashes.into_iter().map(|hash| leonida_core::title_code::fnv1a(hash.as_bytes()));
        Self([of.next(), of.next()])
    }

    fn common(self, other: Self) -> bool {
        self.0.iter().flatten().any(|a| other.0.contains(&Some(*a)))
    }
}

/// What the driver is at, with the programs of each: one number for each making and first bind.
struct At {
    next: u64,
    makings: Vec<(u64, Programs)>,
    binds: Vec<(u64, Programs)>,
}

impl At {
    fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn meets(&self, programs: Programs) -> Option<u64> {
        self.makings.iter().find(|m| m.1.common(programs)).map(|m| m.0)
    }
}

/// What a driver is asked for at the moment.
pub(super) struct Driver {
    at: Mutex<At>,
    /// A first bind is over.
    bound: Condvar,
}

/// The host's.
static DRIVER: Driver = Driver::new();

pub(super) fn driver() -> &'static Driver {
    &DRIVER
}

/// A first bind under way, while it lives.
pub(super) struct Binding<'d> {
    /// Whether a making with a program in common runs beside it.
    pub(super) beside: bool,
    driver: &'d Driver,
    number: u64,
}

impl Drop for Binding<'_> {
    fn drop(&mut self) {
        self.driver.at().binds.retain(|b| b.0 != self.number);
        self.driver.bound.notify_all();
    }
}

/// A making under way, while it lives.
struct Making<'d> {
    driver: &'d Driver,
    number: u64,
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        self.driver.at().makings.retain(|m| m.0 != self.number);
    }
}

impl Driver {
    pub(super) const fn new() -> Self {
        Self { at: Mutex::new(At { next: 0, makings: Vec::new(), binds: Vec::new() }), bound: Condvar::new() }
    }

    fn at(&self) -> MutexGuard<'_, At> {
        self.at.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `call`, a making of a pipeline with `programs`, behind the first binds under way with one of them.
    pub(super) fn making<T>(&self, programs: Programs, call: impl FnOnce() -> T) -> T {
        let binds = |at: &mut At| at.binds.iter().any(|b| b.1.common(programs));
        let mut at = self.at();
        if binds(&mut at) {
            MAKINGS_WAITED.fetch_add(1, Relaxed);
            let (now, over) = self.bound.wait_timeout_while(at, MAKING_WAITS, binds).unwrap_or_else(|e| e.into_inner());
            at = now;
            if over.timed_out() {
                MAKINGS_BESIDE.fetch_add(1, Relaxed);
            }
        }
        let number = at.number();
        at.makings.push((number, programs));
        drop(at);
        let _making = Making { driver: self, number };
        call()
    }

    /// The making with one of `programs` that runs for longest, by its number (from 1).
    pub(super) fn meets(&self, programs: Programs) -> Option<u64> {
        self.at().meets(programs)
    }

    /// A first bind with `programs` begins, unless it meets a making and is not to go `through` beside it.
    pub(super) fn binding(&self, programs: Programs, through: bool) -> Option<Binding<'_>> {
        let mut at = self.at();
        let beside = at.meets(programs).is_some();
        if beside && !through {
            return None;
        }
        let number = at.number();
        at.binds.push((number, programs));
        Some(Binding { beside, driver: self, number })
    }
}

/// How often each thing happened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    /// Variants asked for later.
    pub(super) asked_later: u64,
    /// Makings that waited for a first bind.
    pub(super) makings_waited: u64,
    /// Of these, the ones that began beside it after all, their time over.
    pub(super) makings_beside: u64,
    /// Draws left out.
    pub(super) left_out: u64,
    /// The longest the draws of one pipeline were left out, in ms.
    pub(super) longest_ms: u64,
    /// First binds let through beside a making.
    pub(super) let_through: u64,
}

static ASKED_LATER: AtomicU64 = AtomicU64::new(0);
static MAKINGS_WAITED: AtomicU64 = AtomicU64::new(0);
static MAKINGS_BESIDE: AtomicU64 = AtomicU64::new(0);
pub(super) static LEFT_OUT: AtomicU64 = AtomicU64::new(0);
pub(super) static LONGEST_MS: AtomicU64 = AtomicU64::new(0);
pub(super) static LET_THROUGH: AtomicU64 = AtomicU64::new(0);

pub(super) fn counted() -> Counts {
    let of = |n: &AtomicU64| n.load(Relaxed);
    Counts {
        asked_later: of(&ASKED_LATER),
        makings_waited: of(&MAKINGS_WAITED),
        makings_beside: of(&MAKINGS_BESIDE),
        left_out: of(&LEFT_OUT),
        longest_ms: of(&LONGEST_MS),
        let_through: of(&LET_THROUGH),
    }
}

#[cfg(test)]
thread_local! {
    /// For the tests on this thread: on or off, whatever the card another test asked for.
    pub(crate) static TEST_ON: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether makings and first binds are kept apart.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    static ASKED: OnceLock<Option<bool>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_PSO_MAKING_APART");
        set.then_some(on)
    });
    // (The card is asked each time: known once the host's device is there.)
    on_for(leonida_shader::emit::host_nvidia(), crate::by_generation::is_blackwell(), asked)
}

/// [`on`], on an NVIDIA card or another, one of the RTX 50 series or not, with the switch as `asked` for, or not set.
fn on_for(nvidia: bool, rtx_50: bool, asked: Option<bool>) -> bool {
    nvidia && asked.unwrap_or(rtx_50)
}

thread_local! {
    /// The programs of the pipeline this thread makes ([`making_of`]).
    static MAKES: Cell<Option<Programs>> = const { Cell::new(None) };
}

/// Runs `f`, which makes, or lets go of, the pipeline made of `shaders`: the driver's calls in it ([`call`]) wait for
/// first binds.
pub(super) fn making_of<T>(shaders: &[Arc<super::Shader>], f: impl FnOnce() -> T) -> T {
    making_with(Programs::of(shaders.iter().map(|s| s.hash.as_str())), f)
}

/// [`making_of`], of `programs`.
fn making_with<T>(programs: Programs, f: impl FnOnce() -> T) -> T {
    struct Back(Option<Programs>);
    impl Drop for Back {
        fn drop(&mut self) {
            MAKES.set(self.0);
        }
    }
    let _back = Back(MAKES.replace(Some(programs)));
    f()
}

/// A call of the driver's that makes or lets go of a pipeline.
pub(super) fn call<T>(f: impl FnOnce() -> T) -> T {
    match MAKES.get() {
        Some(programs) if on() => DRIVER.making(programs, f),
        _ => f(),
    }
}

/// Whether a variant not asked for yet is asked for: its base was first bound in a list sent in frame `sent`, `frame` is
/// the one begun last, and it waited for `waited` ms.
fn due(sent: Option<u64>, frame: u64, waited: u64) -> bool {
    match sent {
        Some(sent) => frame >= sent + FRAMES_BEHIND,
        None => waited >= NEVER_SENT_MS,
    }
}

/// The variants to be asked for later.
pub(super) struct Later(Mutex<Vec<Waiting>>);

struct Waiting {
    variant: Arc<Pending>,
    /// Of its base's first bind.
    base: Arc<Sent>,
    /// When it was put here, in ms.
    since: u64,
}

pub(super) static LATER: Later = Later::new();

impl Later {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Whether `variant`, which nobody asked for yet, is to be asked for later, for its base's `first` bind.
    pub(super) fn takes(&self, variant: &Arc<Pending>, first: &FirstBind, frame: u64, now: u64) -> bool {
        let mut waiting = self.waiting();
        let at = waiting.iter().position(|w| Arc::ptr_eq(&w.variant, variant));
        let waited = at.map_or(0, |at| now.saturating_sub(waiting[at].since));
        if due(first.sent(), frame, waited) {
            at.inspect(|&at| drop(waiting.swap_remove(at)));
            return false;
        }
        if at.is_none() {
            waiting.push(Waiting { variant: variant.clone(), base: first.told(), since: now });
            ASKED_LATER.fetch_add(1, Relaxed);
        }
        true
    }

    /// Those whose time has come.
    fn come(&self, frame: u64, now: u64) -> Vec<Arc<Pending>> {
        let mut waiting = self.waiting();
        waiting.extract_if(.., |w| due(w.base.frame(), frame, now.saturating_sub(w.since))).map(|w| w.variant).collect()
    }

    fn waiting(&self) -> MutexGuard<'_, Vec<Waiting>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// For tests: runs `f` beside the making of a pipeline with `programs`.
#[cfg(test)]
pub(crate) fn beside_a_making_of<T>(programs: [&str; 2], f: impl FnOnce() -> T) -> T {
    DRIVER.making(Programs::of(programs), f)
}

/// Whether a draw does not ask for `variant` yet: `first`, its base's first bind, is still to come, or came just now.
#[inline]
pub(super) fn asks_later(variant: &Arc<Pending>, first: &FirstBind) -> bool {
    #[cold]
    #[inline(never)]
    fn unasked(variant: &Arc<Pending>, first: &FirstBind) -> bool {
        on() && LATER.takes(variant, first, crate::frame::current(), crate::host::now_ms())
    }
    super::make::unasked(variant) && unasked(variant, first)
}

fn programs_of(made: &HostPipeline) -> Programs {
    Programs::of(made.stages.iter().map(|s| s.shader.hash.as_str()))
}

/// Whether variant `made` is not used yet, as while it was made: its first bind would meet a making.
#[inline]
pub(super) fn puts_off(made: &HostPipeline) -> bool {
    #[cold]
    #[inline(never)]
    fn unbound(made: &HostPipeline) -> bool {
        on() && made.first_bind.put_off(&DRIVER, programs_of(made), crate::host::now_ms())
    }
    !made.first_bind.is_bound() && unbound(made)
}

/// Whether `made` is first bound now, ahead of the draw that will need it: it was not bound, and meets no making.
pub(crate) fn binds_ahead(made: &HostPipeline) -> bool {
    !made.first_bind.is_bound() && on() && DRIVER.meets(programs_of(made)).is_none()
}

/// Whether the counts are said now: changed since they were `said`, and that a minute ago or never.
fn says(said: Option<(Counts, u64)>, counts: Counts, now: u64) -> bool {
    let (before, at) = said.unwrap_or_default();
    counts != before && (said.is_none() || now.saturating_sub(at) >= 60_000)
}

/// The counts, in words.
pub(super) fn line() -> String {
    let c = counted();
    format!(
        "pipelines kept from being made beside the first bind of one with a program in common (LEONIDA_PSO_MAKING_APART): \
         fade variants asked for later {}, makings that waited for a first bind {} ({} began beside it all the same, after \
         a second), draws left out {} (one pipeline's for {} ms at most), first binds let through beside a making {}",
        c.asked_later, c.makings_waited, c.makings_beside, c.left_out, c.longest_ms, c.let_through
    )
}

/// A frame begins: the variants whose time has come are asked for, and the counts said where they are to be.
pub(crate) fn frame_begins() {
    if !on() {
        return;
    }
    let now = crate::host::now_ms();
    for variant in LATER.come(crate::frame::current(), now) {
        // (It waits for nothing: `super::make::unasked`.)
        let _ = super::make::ready(&variant);
    }
    static SAID: Mutex<Option<(Counts, u64)>> = Mutex::new(None);
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let counts = counted();
    if says(*said, counts, now) {
        *said = Some((counts, now));
        tracing::info!("{}", line());
    }
}

/// The counts for the report of a lost card, wherever this is on: "nothing happened" is an answer too.
pub(crate) fn at_a_loss() -> Option<String> {
    on().then(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc::channel;

    const MESH: &str = "7affbd5bbaa830f3";
    const PIXEL: &str = "7c649c422f6208e4";
    const VARIANT: &str = "9d0d11bffca13720";
    const OTHER: [&str; 2] = ["58017e2407237116", "ed734c953c0eac78"];

    /// Long enough for a thread that waits for nothing to be through.
    const A_WHILE: Duration = Duration::from_millis(50);

    #[test]
    fn a_making_waits_for_the_first_bind_of_a_pipeline_with_a_program_in_common() {
        let driver = Driver::new();
        let bind = driver.binding(Programs::of([MESH, PIXEL]), false).expect("nothing is made");
        let (made, before) = (AtomicU64::new(0), counted().makings_waited);
        std::thread::scope(|scope| {
            // The mesh program of the one bound, and its pixel program.
            for programs in [[MESH, VARIANT], [OTHER[0], PIXEL]] {
                let (driver, made) = (&driver, &made);
                scope.spawn(move || driver.making(Programs::of(programs), || made.fetch_add(1, SeqCst)));
            }
            // One of other programs is made meanwhile, this thread the one that binds.
            driver.making(Programs::of(OTHER), || {});
            // (Until both wait, or neither does.)
            let began = std::time::Instant::now();
            while counted().makings_waited < before + 2 && began.elapsed() < MAKING_WAITS / 4 {
                std::thread::yield_now();
            }
            std::thread::sleep(A_WHILE);
            assert_eq!(made.load(SeqCst), 0, "made beside the first bind");
            drop(bind);
            std::thread::sleep(MAKING_WAITS / 2);
            assert_eq!(made.load(SeqCst), 2, "not told that the bind is over");
        });
    }

    /// (The bind is this thread's, and does not end: nothing else would let the making go on.)
    #[test]
    fn a_making_whose_time_to_wait_is_over_is_counted_as_beside_the_bind() {
        let (driver, before) = (Driver::new(), counted());
        let _bind = driver.binding(Programs::of([MESH, PIXEL]), false).expect("nothing is made");
        driver.making(Programs::of([MESH, VARIANT]), || {});
        let after = counted();
        assert!(after.makings_waited > before.makings_waited);
        assert_eq!(after.makings_beside, before.makings_beside + 1);
    }

    #[test]
    fn a_first_bind_meets_the_makings_with_a_program_in_common_and_no_other() {
        let driver = Driver::new();
        let of = Programs::of([MESH, PIXEL]);
        driver.making(Programs::of([MESH, VARIANT]), || {
            assert!(driver.meets(of).is_some());
            assert!(driver.binding(of, false).is_none());
            assert!(driver.binding(of, true).is_some_and(|b| b.beside));
            assert!(driver.meets(Programs::of(OTHER)).is_none());
            assert!(driver.binding(Programs::of(OTHER), false).is_some_and(|b| !b.beside));
        });
        assert!(driver.meets(of).is_none(), "it is over");
        assert!(driver.binding(of, false).is_some_and(|b| !b.beside));
    }

    /// A making that panics is over too, and so is a bind.
    #[test]
    fn what_panics_stands_in_nobodys_way() {
        let driver = Driver::new();
        let of = Programs::of([MESH, PIXEL]);
        let mut met = false;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            driver.making(of, || {
                met = driver.meets(of).is_some();
                std::panic::resume_unwind(Box::new(()));
            })
        }));
        assert!(met && driver.meets(of).is_none());
        let (told, tells) = channel();
        std::thread::scope(|scope| {
            let _ = scope
                .spawn(|| {
                    let _bind = driver.binding(of, false);
                    std::panic::resume_unwind(Box::new(()));
                })
                .join();
            scope.spawn(|| driver.making(of, || told.send(()).unwrap()));
            tells.recv_timeout(Duration::from_millis(500)).expect("made at once");
        });
    }

    /// The three calls by which the title's pipelines are made, on the software device: each is asked for something it
    /// refuses, behind the first bind of a pipeline with a program in common.
    #[test]
    fn each_of_the_drivers_calls_waits_for_the_first_bind() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::core::Interface;
        let Some(gpu) = crate::rr::software::warp() else { return eprintln!("no software device: not tried") };
        let device: ID3D12Device = gpu.device.cast().unwrap();
        // SAFETY: descriptions of nothing, which the runtime refuses.
        let compute = || unsafe { super::super::compiler_guard::compute(&device, &D3D12_COMPUTE_PIPELINE_STATE_DESC::default()).is_err() };
        // SAFETY: as above.
        let graphics = || unsafe { super::super::compiler_guard::graphics(&device, &D3D12_GRAPHICS_PIPELINE_STATE_DESC::default()).is_err() };
        // SAFETY: as above.
        let stream = || unsafe {
            super::super::compiler_guard::stream(&device.cast().unwrap(), &D3D12_PIPELINE_STATE_STREAM_DESC::default()).is_err()
        };
        TEST_ON.set(Some(true));
        // (Programs of this test's own: the host's driver is shared by all of them.)
        let of = |pixel| Programs::of(["each of the calls", pixel]);
        for (name, make) in [("compute", &compute as &(dyn Fn() -> bool + Sync)), ("graphics", &graphics), ("stream", &stream)] {
            let bind = driver().binding(of("bound"), false).expect("nothing is made");
            let made = AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    TEST_ON.set(Some(true));
                    made.store(making_with(of("made"), make), SeqCst);
                });
                std::thread::sleep(A_WHILE);
                assert!(!made.load(SeqCst), "{name}: beside the first bind");
                drop(bind);
            });
            assert!(made.load(SeqCst), "{name}");
            // Not one of the title's: it waits for nothing.
            let _bind = driver().binding(of("bound"), false);
            assert!(make(), "{name}");
            // Nor where the switch is off, or on another maker's card.
            TEST_ON.set(Some(false));
            assert!(making_with(of("made"), make), "{name}");
            TEST_ON.set(Some(true));
        }
    }

    /// The RTX 50 series, another NVIDIA card, another maker's.
    #[test]
    fn the_rtx_50_alone_and_another_nvidia_card_where_it_is_asked_for() {
        let cards = [(true, true), (true, false), (false, false)];
        let on = |asked| cards.map(|(nvidia, rtx_50)| on_for(nvidia, rtx_50, asked));
        assert_eq!(on(None), [true, false, false]);
        assert_eq!(on(Some(true)), [true, true, false]);
        assert_eq!(on(Some(false)), [false; 3]);
    }

    /// The frame its base's list was sent in and the two behind it; a base bound in no list that was sent (seen for a
    /// frame, never drawn again) has its variant asked for all the same.
    #[test]
    fn a_variant_is_asked_for_two_frames_after_its_bases_list_was_sent() {
        assert_eq!([10, 11, 12, 13].map(|frame| due(Some(10), frame, 0)), [false, false, true, true]);
        assert!(!due(Some(10), 11, 60_000), "however long the frame");
        assert_eq!([0, 999, 1_000].map(|waited| due(None, 500, waited)), [false, false, true]);
    }

    /// On, and nothing happened: said as well, or it could not be told from off.
    #[test]
    fn with_a_lost_card_the_counts_are_said_wherever_this_is_on() {
        TEST_ON.set(Some(true));
        assert_eq!(at_a_loss(), Some(line()));
        TEST_ON.set(Some(false));
        assert_eq!(at_a_loss(), None);
    }

    /// What no test without a card runs, read from the sources: each making of a title pipeline in the game and its
    /// letting go say its programs, the first bind goes through its door, whose draw is dropped where it says so, and a
    /// beginning frame looks here.
    #[test]
    fn the_game_goes_through_here() {
        let code = |text: &str| {
            let lines = text.lines().map(str::trim).filter(|l| !l.starts_with("//"));
            lines.collect::<Vec<_>>().join(" ")
        };
        let make = code(include_str!("make.rs"));
        let make = &make[..make.find("#[cfg(test)] mod tests").expect("its tests")];
        let from = make.find("let made = super::apart::making_of(shaders, || super::library::making_title(").expect("the making");
        let made = &make[from..from + make[from..].find("}));").expect("its end")];
        assert_eq!(made.matches("HostPipeline::new(").count(), 2, "the pipeline and its variant");
        assert_eq!(make.matches("HostPipeline::new(").count(), 2, "and no other");
        assert!(make.contains("super::apart::making_of(shaders, || super::apart::call(|| drop(made)))"));

        let draw = code(include_str!("../draw.rs"));
        assert_eq!(draw.matches(".first_bind.run(").count(), 1);
        let pipelines = code(include_str!("../pipeline.rs"));
        assert!(pipelines.contains("make::ready(variant).filter(|made| !apart::puts_off(made))"));
        assert_eq!(draw.matches("if !self.sets_for(list, p, raw.pso.as_ref().map(|made| &made.0), compute) { return false; }").count(), 1);
        assert!(code(include_str!("../frame.rs")).contains("crate::pipeline::apart::frame_begins();"));
    }

    fn variant(name: &str) -> Arc<Pending> {
        Arc::new(Pending::quad_of(&super::super::make::refused_for_a_list(name)))
    }

    #[test]
    fn a_variant_waits_once_and_comes_when_its_bases_list_is_two_frames_back() {
        let (later, before) = (Later::new(), counted());
        let (base, variant) = (FirstBind::default(), variant("0123456789abcdef0123456789abcd11"));
        assert!(later.takes(&variant, &base, 7, 100) && later.takes(&variant, &base, 7, 100), "not in the draw that binds its base");
        assert!(counted().asked_later > before.asked_later);
        assert!(later.come(8, 120).is_empty());
        base.told().sent(8);
        assert!(later.come(9, 140).is_empty());
        let come = later.come(10, 160);
        assert!(come.len() == 1 && Arc::ptr_eq(&come[0], &variant), "once: {}", come.len());
        assert!(later.come(11, 180).is_empty());
        // Another draw of it, and a base first bound long ago: asked for by the draw itself.
        assert!(!later.takes(&variant, &base, 11, 180));
        assert!(later.come(500, 9_000).is_empty());
    }

    /// Seen for one frame, its list never sent, and never drawn again.
    #[test]
    fn a_variant_whose_base_is_never_drawn_again_is_asked_for_all_the_same() {
        let later = Later::new();
        let (base, variant) = (FirstBind::default(), variant("0123456789abcdef0123456789abcd12"));
        assert!(later.takes(&variant, &base, 7, 100));
        assert!(later.come(60, 1_099).is_empty());
        assert_eq!(later.come(61, 1_100).len(), 1);
        // And by a draw, where no frame begins meanwhile.
        assert!(later.takes(&variant, &base, 61, 2_000));
        assert!(!later.takes(&variant, &base, 61, 3_000));
        assert!(later.come(62, 9_000).is_empty());
    }

    #[test]
    fn the_counts_are_said_at_once_and_then_once_a_minute_and_only_where_they_changed() {
        let (none, some) = (Counts::default(), Counts { let_through: 1, ..Counts::default() });
        assert!(!says(None, none, 5));
        assert!(says(None, some, 5));
        assert!(!says(Some((some, 5)), Counts { left_out: 9, ..some }, 60_004));
        assert!(says(Some((some, 5)), Counts { left_out: 9, ..some }, 60_005));
        assert!(!says(Some((some, 5)), some, 600_000));
    }
}
