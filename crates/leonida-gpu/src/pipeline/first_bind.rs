//! A pipeline's first bind is made by one thread alone.
//!
//! The title records several lists at once, so two threads can call
//! `SetPipelineState` for a pipeline just made at the same moment. D3D12 lets
//! them, but on NVIDIA (drivers 621.24 and 621.47, RTX 3080 to RTX 5060 Ti)
//! such pairs were seen to fault together on one object of the driver's:
//! `nvwgf2umx.dll` reading 0x444 from a null pointer, or a fast fail
//! (0xC0000409) a moment later. The driver seems to finish a pipeline at its
//! first bind and not to guard that against a second thread. Here one thread
//! binds a new pipeline first while others that bind the same one wait; every
//! bind after that costs one load.
//!
//! On NVIDIA first binds of different pipelines with a shader in common take
//! turns too: with a lock a pipeline the fault was still reported (RTX 5060
//! and 5060 Ti with DLSS frame generation, 621.47), and such pipelines can
//! share an object of the driver's, which a lock by address does not see. One
//! turn for all pipelines was seen to cost 100 ms where many new ones came at
//! once.
//!
//! `LEONIDA_PSO_FIRST_BIND_LOCK`: `0` off, `pso` those of one pipeline alone,
//! `all` one turn for all. The fault was not seen here and the cause is a
//! guess: a precaution. Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use super::apart::{self, Driver, Programs};

/// A pipeline's first bind.
#[derive(Default)]
pub(crate) struct FirstBind {
    /// Whether a bind of the pipeline has returned.
    bound: AtomicBool,
    /// Made where it is first asked for, and not in the pipeline: each draw reads that one.
    more: OnceLock<Box<More>>,
}

/// What nobody asks of a pipeline bound long since.
#[derive(Default)]
struct More {
    /// The makings its draws were left out for ([`apart`]).
    met: Mutex<Met>,
    /// Since when it is put off, a variant, in ms and one; 0: it was not.
    put_off: AtomicU64,
    /// For the list with the first bind.
    sent: Arc<Sent>,
}

/// The making a pipeline's draws were left out for last, by its number (0: none), and when; for how long they were for
/// that one, and for all. In ms, from one draw to the next.
#[derive(Default)]
struct Met {
    making: u64,
    last: Option<u64>,
    this: u64,
    all: u64,
}

/// The frame in which the list with a pipeline's first bind was sent, and one; 0: not sent.
#[derive(Default)]
pub(crate) struct Sent(AtomicU64);

impl Sent {
    /// The list is sent, frame `frame` the one begun last.
    pub(crate) fn sent(&self, frame: u64) {
        self.0.store(frame + 1, Relaxed);
    }

    pub(super) fn frame(&self) -> Option<u64> {
        self.0.load(Relaxed).checked_sub(1)
    }
}

/// What came of a bind ([`FirstBind::run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bound {
    /// Bound, and nobody is to be told.
    Done,
    /// Bound for the first time: its list says when it is sent ([`FirstBind::told`]).
    First,
    /// Not bound: its draw is left out.
    LeftOut,
}

/// The locks, shared by address or by shader: first binds that have nothing in common mostly run side by side.
const STRIPES: usize = 256;
static LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

/// Which first binds wait for each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turns {
    /// None.
    Off,
    /// Those of one pipeline.
    Pipeline,
    /// Those of pipelines with a shader in common.
    Shaders,
    /// All.
    All,
}

fn turns() -> Turns {
    static TURNS: OnceLock<Turns> = OnceLock::new();
    *TURNS.get_or_init(|| turns_of(std::env::var("LEONIDA_PSO_FIRST_BIND_LOCK").ok().as_deref(), leonida_shader::emit::host_nvidia()))
}

/// The switch saying `asked`, with an NVIDIA card (`nvidia`) or another; a word that is none of its own is not heard.
fn turns_of(asked: Option<&str>, nvidia: bool) -> Turns {
    match asked.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Turns::Off,
        "pso" => Turns::Pipeline,
        "all" => Turns::All,
        _ if nvidia => Turns::Shaders,
        _ => Turns::Pipeline,
    }
}

/// The lock of `key`, mixed: an address' low bits are its alignment.
fn stripe(key: u64) -> usize {
    ((key >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - STRIPES.trailing_zeros())) as usize
}

/// The locks a first bind takes: of the pipeline at `address`, made of the shaders with these hashes (one or two; none
/// past the second). In order, each once, so that no two threads wait for each other.
fn stripes<'a>(turns: Turns, address: usize, shaders: impl IntoIterator<Item = &'a str>) -> [Option<usize>; 2] {
    let one = |stripe| [Some(stripe), None];
    match turns {
        Turns::Off => [None; 2],
        Turns::Pipeline => one(stripe(address as u64)),
        Turns::All => one(0),
        Turns::Shaders => {
            let mut of = shaders.into_iter().map(|hash| stripe(leonida_core::title_code::fnv1a(hash.as_bytes())));
            match (of.next(), of.next()) {
                (Some(a), Some(b)) if a != b => [Some(a.min(b)), Some(a.max(b))],
                (Some(a), _) => one(a),
                (None, _) => one(stripe(address as u64)),
            }
        }
    }
}

impl FirstBind {
    /// Runs `bind` of the pipeline at `address`, made of `shaders` (their hashes), alone until one has returned. Beside
    /// the making of a pipeline with a shader in common it is not run where the draw may go without (`may_go_without`,
    /// asked only then).
    #[inline]
    pub(crate) fn run<'a>(
        &self,
        address: usize,
        shaders: impl IntoIterator<Item = &'a str> + Clone,
        may_go_without: impl Fn() -> bool,
        bind: impl FnOnce(),
    ) -> Bound {
        // (Acquire: what the first bind did comes before this one.)
        if self.bound.load(Acquire) {
            bind();
            return Bound::Done;
        }
        let (turns, apart) = (turns(), apart::on());
        if turns == Turns::Off && !apart {
            bind();
            return Bound::Done;
        }
        let from = apart.then(|| (apart::driver(), Programs::of(shaders.clone())));
        self.first(stripes(turns, address, shaders), from, may_go_without, crate::host::now_ms, bind)
    }

    #[cold]
    #[inline(never)]
    fn first(
        &self,
        stripes: [Option<usize>; 2],
        from: Option<(&Driver, Programs)>,
        may_go_without: impl Fn() -> bool,
        now: impl Fn() -> u64,
        bind: impl FnOnce(),
    ) -> Bound {
        loop {
            // (Another thread's may have come first meanwhile: nothing is left out then.)
            if self.bound.load(Acquire) {
                bind();
                return Bound::Done;
            }
            // Asked with no lock held: it looks at the draw's targets.
            let through = match from.and_then(|(driver, programs)| driver.meets(programs)) {
                Some(making) => {
                    if may_go_without() && self.waits(making, now()) {
                        apart::LEFT_OUT.fetch_add(1, Relaxed);
                        return Bound::LeftOut;
                    }
                    true
                }
                None => false,
            };
            let _held = stripes.map(|s| s.map(|s| LOCKS[s].lock().unwrap_or_else(|e| e.into_inner())));
            // Or while this one waited for its turn.
            if self.bound.load(Acquire) {
                bind();
                return Bound::Done;
            }
            let binding = from.map(|(driver, programs)| driver.binding(programs, through));
            if let Some(None) = binding {
                // A making began since the look above.
                continue;
            }
            if binding.as_ref().is_some_and(|b| b.as_ref().is_some_and(|b| b.beside)) {
                apart::LET_THROUGH.fetch_add(1, Relaxed);
            }
            bind();
            self.bound.store(true, Release);
            return if from.is_some() { Bound::First } else { Bound::Done };
        }
    }

    /// Whether its draws are still left out at `now` for `making`, which it meets.
    fn waits(&self, making: u64, now: u64) -> bool {
        let mut met = self.more().met.lock().unwrap_or_else(|e| e.into_inner());
        // (Not drawn for long, the time between is not one it was left out for; but it counts for something, or a pipeline
        // drawn now and then would never come to an end.)
        let gone = met.last.map_or(0, |last| now.saturating_sub(last));
        let gone = if gone <= apart::LEFT_OUT_MS { gone } else { apart::AWAY_MS };
        met.last = Some(now);
        met.all += gone;
        met.this = if met.making == making { met.this + gone } else { 0 };
        met.making = making;
        let waits = met.this < apart::LEFT_OUT_MS && met.all < apart::LEFT_OUT_IN_ALL_MS;
        if waits {
            apart::LONGEST_MS.fetch_max(met.all, Relaxed);
        }
        waits
    }

    /// Whether a variant is not to be used yet, as its first bind would meet a making: its draws run with its base.
    pub(super) fn put_off(&self, driver: &Driver, programs: Programs, now: u64) -> bool {
        if self.bound.load(Acquire) || driver.meets(programs).is_none() {
            return false;
        }
        let since = match self.more().put_off.compare_exchange(0, now + 1, Relaxed, Relaxed) {
            Ok(_) => now,
            Err(since) => since - 1,
        };
        now.saturating_sub(since) < apart::PUT_OFF_MS
    }

    #[cold]
    fn more(&self) -> &More {
        self.more.get_or_init(Box::default)
    }

    /// Whether a bind of it has returned.
    #[inline]
    pub(crate) fn is_bound(&self) -> bool {
        self.bound.load(Acquire)
    }

    /// For the list with the first bind: to be told when it is sent.
    pub(crate) fn told(&self) -> Arc<Sent> {
        self.more().sent.clone()
    }

    /// The frame in which the list with the first bind was sent.
    pub(super) fn sent(&self) -> Option<u64> {
        self.more.get()?.sent.frame()
    }

    #[cfg(test)]
    pub(crate) fn sent_in(&self) -> Option<u64> {
        self.sent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    const ADDRESS: usize = 0x7ff0_1234_5670;
    const PIXEL: &str = "7c649c422f6208e4";

    /// The most binds that ran at once, of eight threads', each a first bind of a pipeline of its own.
    fn at_once(stripes_of: impl Fn(usize) -> [Option<usize>; 2] + Sync) -> usize {
        let (inside, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let (inside, most, start, stripes_of) = (&inside, &most, &start, &stripes_of);
                scope.spawn(move || {
                    let first = FirstBind::default();
                    start.wait();
                    first.first(stripes_of(i), None, || false, || 0, || {
                        most.fetch_max(inside.fetch_add(1, SeqCst) + 1, SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        inside.fetch_sub(1, SeqCst);
                    });
                    assert!(first.bound.load(SeqCst));
                });
            }
        });
        most.into_inner()
    }

    #[test]
    fn the_first_binds_of_one_pipeline_never_overlap() {
        assert_eq!(at_once(|_| stripes(Turns::Pipeline, ADDRESS, [])), 1);
        assert_eq!(at_once(|i| stripes(Turns::All, ADDRESS + i * 0x100, [])), 1);
    }

    /// Two pipelines at addresses of their own, one pixel shader for both.
    #[test]
    fn the_first_binds_of_pipelines_with_one_shader_never_overlap() {
        let vertex = ["7affbd5bbaa830f3", "9d0d11bffca13720"];
        assert_eq!(at_once(|i| stripes(Turns::Shaders, ADDRESS + i * 0x100, [vertex[i % 2], PIXEL])), 1);
    }

    /// The other way round for each second thread: were the locks not taken in one order, these would stand for good.
    #[test]
    fn the_locks_are_taken_in_one_order_and_each_once() {
        let other = "7affbd5bbaa830f3";
        let pair = |a, b| stripes(Turns::Shaders, ADDRESS, [a, b]);
        assert_eq!(pair(PIXEL, other), pair(other, PIXEL));
        let [Some(low), Some(high)] = pair(PIXEL, other) else { panic!("two shaders, two locks") };
        assert!(low < high);
        assert_eq!(pair(PIXEL, PIXEL), stripes(Turns::Shaders, ADDRESS, [PIXEL]));
        assert_eq!(at_once(|i| if i % 2 == 0 { pair(PIXEL, other) } else { pair(other, PIXEL) }), 1);
        assert_eq!(stripes(Turns::Shaders, ADDRESS, []), stripes(Turns::Pipeline, ADDRESS, []), "no shader known");
        assert_eq!(stripes(Turns::Off, ADDRESS, [PIXEL]), [None; 2]);
    }

    #[test]
    fn nvidias_cards_go_by_the_shaders_and_the_switch_by_its_words() {
        for asked in [None, Some(""), Some("1"), Some(" on ")] {
            assert_eq!([true, false].map(|nvidia| turns_of(asked, nvidia)), [Turns::Shaders, Turns::Pipeline], "{asked:?}");
        }
        for nvidia in [true, false] {
            assert_eq!([" PSO\r", "All", "0", "off"].map(|w| turns_of(Some(w), nvidia)), [Turns::Pipeline, Turns::All, Turns::Off, Turns::Off]);
        }
    }

    #[test]
    fn a_bind_after_the_first_takes_no_lock() {
        let first = FirstBind::default();
        first.first(stripes(Turns::Shaders, ADDRESS, [PIXEL]), None, || false, || 0, || {});
        // All held here by this very thread: one taken again would never return.
        let _held: Vec<_> = LOCKS.iter().map(|l| l.lock().unwrap_or_else(|e| e.into_inner())).collect();
        let mut ran = false;
        let bound = first.run(
            ADDRESS,
            std::iter::from_fn(|| -> Option<&str> { panic!("nothing is asked of its shaders") }),
            || panic!("nor of its draw"),
            || ran = true,
        );
        assert!(ran && bound == Bound::Done);
    }

    #[test]
    fn aligned_addresses_spread_over_the_locks() {
        let used: std::collections::HashSet<usize> = (0..1024).map(|i| stripe(0x1_2340_0000 + i * 0x100)).collect();
        assert!(used.iter().all(|&s| s < STRIPES) && used.len() > STRIPES / 2, "{} used", used.len());
    }

    const MESH: &str = "7affbd5bbaa830f3";

    /// A made-up driver, which notes what it is asked for at once: each thing by its two programs, a making or a bind.
    #[derive(Default)]
    struct MadeUp {
        inside: Mutex<Vec<([usize; 2], bool)>>,
        overlaps: AtomicUsize,
    }

    impl MadeUp {
        fn asked(&self, programs: [usize; 2], making: bool) {
            {
                let mut inside = self.inside.lock().unwrap();
                let beside = |(other, made): &&([usize; 2], bool)| *made != making && other.iter().any(|p| programs.contains(p));
                self.overlaps.fetch_add(inside.iter().filter(beside).count(), SeqCst);
                inside.push((programs, making));
            }
            std::thread::sleep(std::time::Duration::from_micros(300));
            let mut inside = self.inside.lock().unwrap();
            let at = inside.iter().position(|i| *i == (programs, making)).unwrap();
            inside.remove(at);
        }
    }

    /// Four threads that make and four that bind for the first time, two mesh programs and many pixel programs among
    /// them: each draw may be left out, and comes again.
    #[test]
    fn a_pipeline_whose_draws_may_be_left_out_is_never_first_bound_beside_a_making_of_its_programs() {
        let names: Vec<String> = (0..400).map(|i| format!("{i:016x}")).collect();
        let of = |p: [usize; 2]| Programs::of(p.map(|p| names[p].as_str()));
        let (driver, card, left_out) = (Driver::new(), MadeUp::default(), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (driver, card, left_out, of, names) = (&driver, &card, &left_out, &of, &names);
                scope.spawn(move || {
                    for i in 0..40 {
                        let programs = [i % 2, 10 + thread * 40 + i];
                        driver.making(of(programs), || card.asked(programs, true));
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                });
                scope.spawn(move || {
                    for i in 0..40 {
                        let programs = [i % 2, 200 + thread * 40 + i];
                        let first = FirstBind::default();
                        let turns = || stripes(Turns::Shaders, 0, programs.map(|p| names[p].as_str()));
                        while first.first(turns(), Some((driver, of(programs))), || true, || 0, || card.asked(programs, false))
                            == Bound::LeftOut
                        {
                            assert!(!first.bound.load(SeqCst));
                            left_out.fetch_add(1, SeqCst);
                            std::thread::yield_now();
                        }
                    }
                });
            }
        });
        assert_eq!(card.overlaps.into_inner(), 0, "a making beside a first bind");
        assert!(left_out.into_inner() > 0, "none was left out: they never met, and this test says nothing");
    }

    /// `first` of a pipeline with the mesh program of one being made, `ms` after the start.
    fn beside_a_making(first: &FirstBind, may_go_without: bool, ms: u64) -> (Bound, bool) {
        let (driver, mut ran) = (Driver::new(), false);
        let bound = driver.making(Programs::of([MESH, "9d0d11bffca13720"]), || {
            first.first([None; 2], Some((&driver, Programs::of([MESH, PIXEL]))), || may_go_without, || ms, || ran = true)
        });
        (bound, ran)
    }

    /// (Were it to wait, this would never end: the making is this thread's.)
    #[test]
    fn a_first_bind_whose_draw_must_be_drawn_goes_through_beside_a_making() {
        let before = apart::counted();
        assert_eq!(beside_a_making(&FirstBind::default(), false, 0), (Bound::First, true));
        assert!(apart::counted().let_through > before.let_through);
    }

    /// Draws of one pipeline at each of `ms`, beside one making.
    fn left_out_at(first: &FirstBind, driver: &Driver, ms: &[u64]) -> Vec<bool> {
        driver.making(Programs::of([MESH, "9d0d11bffca13720"]), || {
            let from = || Some((driver, Programs::of([MESH, PIXEL])));
            ms.iter().map(|&ms| first.first([None; 2], from(), || true, || ms, || {}) == Bound::LeftOut).collect()
        })
    }

    #[test]
    fn a_draw_is_left_out_for_a_quarter_of_a_second_at_each_making() {
        let (first, driver, before) = (FirstBind::default(), Driver::new(), apart::counted());
        assert_eq!(left_out_at(&first, &driver, &[7_000, 7_150]), [true; 2]);
        // Another making, long after: it counts anew.
        assert_eq!(left_out_at(&first, &driver, &[60_000, 60_200, 60_249, 60_250]), [true, true, true, false]);
        assert!(apart::counted().left_out >= before.left_out + 5);
        assert_eq!(left_out_at(&FirstBind::default(), &driver, &[0, 125, 249, 250]), [true, true, true, false], "one making alone");
        // Bound by another thread meanwhile: nothing is asked.
        let bound = FirstBind::default();
        bound.first([None; 2], None, || false, || 0, || {});
        assert_eq!(left_out_at(&bound, &driver, &[0]), [false]);
    }

    /// One making after another: half a second in all, and the longest of any pipeline is told.
    #[test]
    fn a_draw_is_left_out_for_half_a_second_in_all() {
        let (first, driver) = (FirstBind::default(), Driver::new());
        for from in [0, 200] {
            assert_eq!(left_out_at(&first, &driver, &[from, from + 199]), [true; 2], "{from}");
        }
        assert_eq!(left_out_at(&first, &driver, &[400, 499, 500]), [true, true, false]);
        assert_eq!(apart::counted().longest_ms, 499);
    }

    /// A new making at each frame, or out of sight for a while after each: neither puts the end off.
    #[test]
    fn a_draw_that_meets_another_making_each_time_comes_back_all_the_same() {
        for (frame, most) in [(16, 500), (5, 500), (40, 520), (200, 600), (1_000, 6_000)] {
            let (first, driver) = (FirstBind::default(), Driver::new());
            let left_out = (0..5_000).map(|n| n * frame).take_while(|&ms| left_out_at(&first, &driver, &[ms]) == [true]).last();
            assert!(left_out.is_some_and(|ms| ms < most), "a frame of {frame} ms: left out until {left_out:?} ms");
        }
    }

    /// Its base is drawn meanwhile, so nothing is missing: longer than a draw is left out.
    #[test]
    fn a_variant_that_would_meet_a_making_is_put_off_for_two_seconds_at_most() {
        let (first, driver) = (FirstBind::default(), Driver::new());
        let of = Programs::of([MESH, PIXEL]);
        assert!(!first.put_off(&driver, of, 0), "nothing is made");
        driver.making(Programs::of([MESH, "9d0d11bffca13720"]), || {
            assert!(first.put_off(&driver, of, 100) && first.put_off(&driver, of, 2_099));
            assert!(!first.put_off(&driver, of, 2_100));
        });
        let bound = FirstBind::default();
        bound.first([None; 2], None, || false, || 0, || {});
        driver.making(of, || assert!(!bound.put_off(&driver, of, 0), "bound before"));
    }

    /// Not a moment before: others go by it without a lock.
    #[test]
    fn a_pipeline_is_bound_once_its_bind_has_returned() {
        let first = FirstBind::default();
        first.first([None; 2], None, || false, || 0, || assert!(!first.is_bound()));
        assert!(first.is_bound());
    }

    #[test]
    fn the_list_with_the_first_bind_says_when_it_was_sent() {
        let first = FirstBind::default();
        assert_eq!(first.sent(), None);
        first.told().sent(0);
        assert_eq!(first.sent(), Some(0));
    }
}
