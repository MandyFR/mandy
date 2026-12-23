//! How far the threads that record a split phase are.
//!
//! A phase's function is a straight run of passes. The places in it that every
//! path comes by, here calls of the title's ([`LIGHT`], [`P11`]), divide it into
//! steps: step `n` lies between the `n`th place and the next, step 0 ahead of the
//! first. Each of those calls goes through a stub of ours that says so ([`at`])
//! and goes on to the function called; at a cut a piece ends there instead.
//!
//! A piece that has recorded a step says it is done; a piece that needs what an
//! earlier one does in some steps waits until they are ([`wait`]), here for what
//! passes keep in the title's own memory ([`NEEDS`]), in `super::names` for what
//! they bind by name. A piece waits for steps ahead of it in the phase only, and
//! the first for none: so no two wait for each other, and all are done once each
//! has been begun (`super::rank`). The steps of a piece that ends in any way
//! are done. Should one be waited for all the same for [`PATIENCE`], the waiter
//! goes on without it and the frame counts as lost.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use super::held::{self, Why};
use super::{CallSitePatch, names, now_us};

/// The most steps a phase has, and the most pieces.
pub(super) const STEPS: usize = 64;
pub(super) const PIECES: usize = 5;

const fn place(rva: usize, target: usize) -> CallSitePatch {
    CallSitePatch { name: "step", rva, target }
}

/// The title's note of where it is in the frame: `mark(context, number)`.
const MARK: usize = 0x36_9A50;
/// The binding of a global block's shared table, and its end.
const BIND_BLOCK: usize = 0x52D_22E0;
const END_BLOCK: usize = 0x4FA_7AB0;

/// The places in the lighting phase, in its order.
pub(super) const LIGHT: [CallSitePatch; 63] = [
    place(0x15B_4B71, MARK),
    place(0x15B_4C21, 0x262_26F0),
    place(0x15B_4C84, 0x262_4330),
    place(0x15B_4CE2, BIND_BLOCK),
    place(0x15B_4CEC, 0x33A_2280),
    place(0x15B_4D4A, 0x262_45E0),
    place(0x15B_4D83, 0x57_36A0),
    place(0x15B_4DC1, 0x4FC_6C00),
    // Cut 1, behind the call.
    place(0x15B_4E70, END_BLOCK),
    place(0x15B_4EC4, BIND_BLOCK),
    place(0x15B_4EFD, MARK),
    place(0x15B_4F0E, 0x50C_DE00),
    place(0x15B_511B, END_BLOCK),
    // Cut 2.
    place(0x15B_5120, 0x50C_CB70),
    place(0x15B_54BB, 0xCF_AF50),
    place(0x15B_5546, 0x203_00A0),
    place(0x15B_5550, 0x358_9E60),
    place(0x15B_5717, 0xAD_53A0),
    place(0x15B_5728, 0x359_8EF0),
    place(0x15B_5753, 0x358_3EE0),
    place(0x15B_5787, BIND_BLOCK),
    place(0x15B_57D2, 0xD2_6250),
    place(0x15B_57E3, 0x16C_8250),
    place(0x15B_57F2, 0x35D_89F0),
    place(0x15B_5821, BIND_BLOCK),
    place(0x15B_587F, 0x357_64F0),
    place(0x15B_58AE, MARK),
    place(0x15B_5951, 0x358_1760),
    place(0x15B_59AF, 0x359_8FE0),
    place(0x15B_5A86, 0x200_CB00),
    place(0x15B_5C14, MARK),
    place(0x15B_5C28, 0x357_C7E0),
    place(0x15B_5C32, 0x357_B990),
    place(0x15B_5C37, 0x358_4530),
    // Cut 3.
    place(0x15B_5C66, MARK),
    place(0x15B_5C75, 0x202_F6D0),
    place(0x15B_5DCF, 0x203_02C0),
    place(0x15B_5E08, BIND_BLOCK),
    place(0x15B_5E4C, 0x358_55E0),
    place(0x15B_5E56, 0x358_8110),
    place(0x15B_61ED, 0x1A_CB10),
    place(0x15B_62DC, 0x357_1AA0),
    place(0x15B_62EB, 0x359_A320),
    place(0x15B_62F5, 0x357_2850),
    place(0x15B_632E, MARK),
    place(0x15B_636C, MARK),
    place(0x15B_637B, 0x359_6520),
    place(0x15B_6385, 0x359_8130),
    // Cut 4.
    place(0x15B_63B4, BIND_BLOCK),
    place(0x15B_64C1, 0x35D_AF90),
    place(0x15B_64CB, 0x35D_4260),
    place(0x15B_64FF, 0x142_80C0),
    place(0x15B_655D, 0x262_45A0),
    place(0x15B_6591, 0x24E_76A0),
    place(0x15B_6596, 0x35D_B660),
    place(0x15B_659B, 0x35D_D400),
    place(0x15B_675C, 0x35C_DED0),
    place(0x15B_676B, 0x325_97F0),
    place(0x15B_6A9C, BIND_BLOCK),
    place(0x15B_6B55, END_BLOCK),
    place(0x15B_6C53, 0x512_97D0),
    place(0x15B_6CA9, 0xA0_5A60),
    place(0x15B_6CEE, MARK),
];

/// The places in phase 11.
pub(super) const P11: [CallSitePatch; 30] = [
    place(0x125_8B62, MARK),
    place(0x125_8BE5, 0x533_8C90),
    place(0x125_8C2B, 0x327_5380),
    place(0x125_8C38, 0x262_2EB0),
    place(0x125_8C42, 0x337_2AF0),
    place(0x125_8C4C, 0x1D_9900),
    place(0x125_8EA7, 0x131_E640),
    place(0x125_8ED8, MARK),
    place(0x125_8F16, 0x130_42A0),
    place(0x125_9004, MARK),
    place(0x125_9032, 0x53F_A0A0),
    place(0x125_903F, 0x32B_9E60),
    place(0x125_9087, 0x50C_C3C0),
    place(0x125_908C, 0x327_6190),
    // The cut.
    place(0x125_90BA, MARK),
    place(0x125_90C9, 0x359_8EF0),
    place(0x125_90CE, 0x359_42A0),
    place(0x125_912D, 0x327_8690),
    place(0x125_9137, 0xA5_2D90),
    place(0x125_9141, 0x327_7050),
    place(0x125_91EF, 0xCF_ACB0),
    place(0x125_9222, 0x35D_7DC0),
    place(0x125_9295, 0x359_9560),
    place(0x125_92C8, MARK),
    place(0x125_92D7, 0x14_0590),
    place(0x125_9305, MARK),
    place(0x125_930F, 0x359_6520),
    place(0x125_933D, 0x86_2780),
    place(0x125_936B, 0x359_84B0),
    place(0x125_9370, 0x200_F610),
];

/// The step that begins at `rva`, one of `places`.
const fn step_at(places: &[CallSitePatch], rva: usize) -> u8 {
    let mut i = 0;
    while i < places.len() {
        if places[i].rva == rva {
            return i as u8 + 1;
        }
        i += 1;
    }
    panic!("no step begins there")
}

/// The cuts of the two phases, by the step behind each.
pub(super) const CUT_A1: u8 = step_at(&LIGHT, super::SITE_LIGHT_4E70.rva);
pub(super) const CUT_A2: u8 = step_at(&LIGHT, super::SITE_LIGHT_5120.rva);
pub(super) const CUT_B: u8 = step_at(&LIGHT, super::SITE_LIGHT_49.rva);
pub(super) const CUT_C: u8 = step_at(&LIGHT, super::SITE_LIGHT_63B4.rva);
pub(super) const CUT_P11: u8 = step_at(&P11, super::SITE_P11_6D.rva);
const CUTS: [&[u8]; 2] = [&[CUT_A1, CUT_A2, CUT_B, CUT_C], &[CUT_P11]];

/// The places and the steps of a phase.
pub(super) fn places(phase: u8) -> &'static [CallSitePatch] {
    if phase == 0 { &LIGHT } else { &P11 }
}

pub(super) fn steps_of(phase: u8) -> u8 {
    places(phase).len() as u8 + 1
}

/// Where `step` begins, for the log (step 0: where the first place is).
pub(super) fn place_of(phase: u8, step: u8) -> usize {
    places(phase)[usize::from(step.max(1)) - 1].rva
}

/// The cut `step` lies behind, from 1 (0: it is no cut).
pub(super) fn cut_of(phase: u8, step: u8) -> usize {
    CUTS[usize::from(phase)].iter().position(|&cut| cut == step).map_or(0, |cut| cut + 1)
}

/// How many cuts lie ahead of `step` or at it: the piece it is in where there
/// are the most.
pub(super) fn stretch_of(phase: u8, step: u8) -> usize {
    CUTS[usize::from(phase)].iter().filter(|&&cut| cut <= step).count()
}

/// The first step of each piece where the phase is in `pieces`, and the step
/// behind the last.
pub(super) fn bounds(phase: u8, pieces: u8) -> ([u8; PIECES + 1], usize) {
    let end = steps_of(phase);
    let cuts: &[u8] = match (phase, pieces) {
        (_, 0 | 1) => &[],
        (0, 2) => &[CUT_B],
        (0, 3) => &[CUT_B, CUT_C],
        (0, 4) => &[CUT_A2, CUT_B, CUT_C],
        (0, _) => &[CUT_A1, CUT_A2, CUT_B, CUT_C],
        _ => &[CUT_P11],
    };
    let mut out = [end; PIECES + 1];
    out[0] = 0;
    out[1..=cuts.len()].copy_from_slice(cuts);
    (out, cuts.len() + 1)
}

/// The steps from `from` up to `to`.
pub(super) const fn between(from: u8, to: u8) -> u64 {
    before(to) & !before(from)
}

/// The steps ahead of `step`.
pub(super) const fn before(step: u8) -> u64 {
    if step >= 64 { u64::MAX } else { (1 << step) - 1 }
}

/// What a step needs of the title's own memory: the step (by its place), and
/// the steps that must be done. Read off the code: of all the words the passes
/// of the phase use, followed through every function they call by name, those
/// that one writes and another uses and that no other phase touches at the same
/// time.
///
/// - `0x8769d2c` and `0x8769dc4` are written at `title+0x15b57e3` and read at
///   `title+0x15b64ff`, where `0x8d422a0` and `0x8d422b0` are written, last read
///   by a pass before it at `title+0x15b57f2`.
/// - The mirrors at `title+0x15b621b` cull and draw by the batch renderer
///   (`title+0x146c320`), and so does the end of the phase.
pub(super) const NEEDS: [(u8, u64); 2] = [
    (step_at(&LIGHT, 0x15B_64FF), between(step_at(&LIGHT, 0x15B_57E3), step_at(&LIGHT, 0x15B_5821))),
    (step_at(&LIGHT, 0x15B_6C53), between(step_at(&LIGHT, 0x15B_61ED), step_at(&LIGHT, 0x15B_62DC))),
];
/// What the mirrors' pass of the third piece needs, ahead of its first call
/// (`title+0x15b6207`, which not every path takes): the second piece past mark
/// 47, by which its own mirrors' pass is done.
pub(super) const MIRRORS_NEED: u64 = before(step_at(&LIGHT, 0x15B_58AE));

/// What a thread records of a phase that is looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Here {
    /// 0: lighting; 1: phase 11.
    pub(super) phase: u8,
    /// Its place among the frame's pieces, and how many they are.
    pub(super) piece: u8,
    pub(super) pieces: u8,
    /// The steps it records: the first, and the one behind the last.
    pub(super) from: u8,
    pub(super) to: u8,
    /// The step it is in.
    pub(super) step: u8,
    /// The whole phase in one.
    pub(super) whole: bool,
    /// The frame it belongs to ([`Progress`]).
    pub(super) epoch: u64,
}

impl Here {
    /// Piece `piece` of `pieces` of this frame's `phase`, at its beginning.
    pub(super) fn of(phase: u8, piece: u8, pieces: u8) -> Self {
        let (bounds, n) = bounds(phase, pieces);
        debug_assert!(usize::from(piece) < n);
        let (from, to) = (bounds[usize::from(piece)], bounds[usize::from(piece) + 1]);
        Self { phase, piece, pieces, from, to, step: from, whole: pieces < 2, epoch: PROGRESS[usize::from(phase)].epoch.load(SeqCst) }
    }

    pub(super) fn is_last(&self) -> bool {
        self.piece + 1 >= self.pieces
    }
}

thread_local! {
    static HERE: Cell<Option<Here>> = const { Cell::new(None) };
    /// When this thread's step began, and its piece; and what it has waited in
    /// each.
    static BEGAN: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
    /// When its piece came to a cut and ended there (0: it did not).
    static ENDED: Cell<u64> = const { Cell::new(0) };
    static WAITED: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
}

/// What this thread records, if it is looked at.
#[inline]
pub(super) fn here() -> Option<Here> {
    HERE.get()
}

pub(super) fn begin(here: Here) {
    HERE.set(Some(here));
    BEGAN.set([now_us(); 2]);
    WAITED.set([0; 2]);
    ENDED.set(0);
}

/// Microseconds since this thread's piece ended at its cut (0: it did not).
pub(super) fn closing_us() -> u64 {
    match ENDED.get() {
        0 => 0,
        ended => now_us().saturating_sub(ended),
    }
}

/// Microseconds this thread's piece has recorded, without its waits; and what it
/// has waited.
pub(super) fn worked_us() -> u64 {
    now_us().saturating_sub(BEGAN.get()[1]).saturating_sub(waited_us())
}

pub(super) fn waited_us() -> u64 {
    WAITED.get()[1]
}

/// Microseconds each step was recorded for, without waits, and how often, since
/// the last line in the log.
static STEP_US: [[AtomicU64; STEPS]; 2] = [const { [const { AtomicU64::new(0) }; STEPS] }; 2];
static STEP_TIMES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Longer than any step takes, one that waits for a pipeline to be compiled on a
/// loaded processor included: who gives up reads what the frame before left.
const PATIENCE: Duration = Duration::from_secs(10);
/// The waits given up.
pub(super) static GIVEN_UP: AtomicU32 = AtomicU32::new(0);

/// How far a phase's pieces are this frame.
struct Progress {
    /// Counts the frames that are split.
    epoch: AtomicU64,
    /// The steps that are done.
    done: AtomicU64,
    /// Threads about to sleep until more are.
    waiting: AtomicU32,
    lock: Mutex<()>,
    more: Condvar,
}

static PROGRESS: [Progress; 2] = [const { Progress::new() }; 2];

impl Progress {
    const fn new() -> Self {
        Self { epoch: AtomicU64::new(0), done: AtomicU64::new(u64::MAX), waiting: AtomicU32::new(0), lock: Mutex::new(()), more: Condvar::new() }
    }

    fn wake(&self) {
        if self.waiting.load(SeqCst) != 0 {
            // Under the lock: who counts as waiting has not looked yet, or sleeps.
            drop(self.lock.lock().unwrap_or_else(|e| e.into_inner()));
            self.more.notify_all();
        }
    }

    fn there(&self, epoch: u64, steps: u64) -> bool {
        self.done.load(SeqCst) & steps == steps || self.epoch.load(SeqCst) != epoch
    }

    /// Waits for `steps`; false if they are not there after [`PATIENCE`].
    fn wait(&self, epoch: u64, steps: u64) -> bool {
        self.waiting.fetch_add(1, SeqCst);
        let held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (held, timeout) =
            self.more.wait_timeout_while(held, PATIENCE, |()| !self.there(epoch, steps)).unwrap_or_else(|e| e.into_inner());
        drop(held);
        self.waiting.fetch_sub(1, SeqCst);
        !timeout.timed_out()
    }
}

/// The render thread begins a frame whose `phase` is split: no step is done.
pub(super) fn frame_started(phase: u8) {
    let p = &PROGRESS[usize::from(phase)];
    p.done.store(0, SeqCst);
    p.epoch.fetch_add(1, SeqCst);
    // A thread that waits in an older frame (there is none once its pieces are done) goes on.
    p.wake();
}

/// Whether all of `steps` are done.
pub(super) fn done(phase: u8, steps: u64) -> bool {
    PROGRESS[usize::from(phase)].done.load(SeqCst) & steps == steps
}

/// All of `steps` are done, whoever records them.
pub(super) fn say_done(phase: u8, steps: u64) {
    let p = &PROGRESS[usize::from(phase)];
    held::done(phase, steps);
    p.done.fetch_or(steps, SeqCst);
    p.wake();
}

/// Waits until `steps`, which lie ahead of what this thread records, are done, for
/// `why`. Whether it had to; the time counts as no work of its own.
pub(super) fn wait(here: &Here, steps: u64, why: Why) -> bool {
    debug_assert_eq!(steps & !before(here.from), 0, "a piece waits for what is ahead of it");
    let p = &PROGRESS[usize::from(here.phase)];
    if steps == 0 || p.there(here.epoch, steps) {
        return false;
    }
    let start = now_us();
    if !p.wait(here.epoch, steps) {
        GIVEN_UP.fetch_add(1, Relaxed);
        tracing::warn!("phase split: piece {} of phase {} went on without steps {steps:#x} (done: {:#x})", here.piece, here.phase, p.done.load(SeqCst));
        names::PHASES[usize::from(here.phase)].lost_one();
    }
    let us = now_us().saturating_sub(start);
    held::waited(here.phase, here.piece, steps, why, us);
    WAITED.set(WAITED.get().map(|w| w + us));
    true
}

/// The steps piece `piece` records, of the frame `here` belongs to.
pub(super) fn of_piece(here: &Here, piece: u8) -> u64 {
    let bounds = bounds(here.phase, here.pieces).0;
    between(bounds[usize::from(piece)], bounds[usize::from(piece) + 1])
}

/// The first of them.
pub(super) fn first_of_piece(here: &Here, piece: u8) -> u64 {
    1 << bounds(here.phase, here.pieces).0[usize::from(piece)]
}

/// This thread is where `step` of `phase` begins. Whether its piece ends here
/// ([`end`] is then to be said).
pub(super) fn at(phase: u8, step: u8) -> bool {
    let Some(mut here) = HERE.get() else { return false };
    // (A place in front of it: the phase's prologue has none, so none is come by.)
    if here.phase != phase || step <= here.step {
        return false;
    }
    names::look(&here);
    let ended = between(here.step, step);
    spent(&here);
    let cut = cut_of(phase, step);
    if cut != 0 {
        names::at_cut(&here, cut);
    }
    if !here.whole && step == here.to {
        // Its names are kept before its last step is done ([`end`]).
        ENDED.set(now_us());
        return true;
    }
    if !here.whole {
        say_done(phase, ended);
    }
    here.step = step;
    HERE.set(Some(here));
    if phase == 0
        && let Some((_, steps)) = NEEDS.iter().find(|need| need.0 == step)
    {
        names::needs(&here, *steps, Why::Memory);
    }
    false
}

/// Notes how long this thread's step took so far, without its waits.
fn spent(here: &Here) {
    let (now, [began, piece], [waited, all]) = (now_us(), BEGAN.get(), WAITED.get());
    STEP_US[usize::from(here.phase)][usize::from(here.step)].fetch_add(now.saturating_sub(began).saturating_sub(waited), Relaxed);
    BEGAN.set([now, piece]);
    WAITED.set([0, all]);
}

/// This thread's piece is over: all it records is done. What it leaves by name
/// is kept already (`names::end`), or never will be.
pub(super) fn left(here: &Here) {
    if here.from == 0 {
        STEP_TIMES[usize::from(here.phase)].fetch_add(1, Relaxed);
    }
    if let Some(here) = HERE.get() {
        spent(&here);
    }
    if !here.whole {
        say_done(here.phase, between(here.from, here.to));
    }
}

pub(super) fn forget() {
    HERE.set(None);
}

/// For the log: the longest steps of `phase`, by where they begin, a frame's
/// milliseconds each.
pub(super) fn says(phase: u8) -> String {
    let frames = STEP_TIMES[usize::from(phase)].swap(0, Relaxed).max(1) as f64;
    let us = STEP_US[usize::from(phase)].each_ref().map(|us| us.swap(0, Relaxed));
    let mut longest: Vec<(u64, usize)> = us.iter().copied().zip(0..).filter(|&(us, _)| us as f64 / frames >= 250.0).collect();
    longest.sort_unstable_by(|a, b| b.cmp(a));
    longest.truncate(12);
    longest.sort_unstable_by_key(|l| l.1);
    longest.iter().map(|&(us, step)| format!("{:x} {:.2}", place_of(phase, step as u8), us as f64 / frames / 1e3)).collect::<Vec<_>>().join(", ")
}
