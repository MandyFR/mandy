//! What the time of the title's longest render phases is made of
//! (`LEONIDA_PHASE_STATS=1`, with [`crate::phasestats`]): while a thread
//! records a phase, its time is split by the kind of work it is in ([`Kind`]),
//! and the time the thread was off the processor (waiting, or put aside by
//! Windows for another thread) is taken from its cycle count.
//!
//! A place of the layer that does one kind of work says so with [`enter`]
//! until what it returns is dropped. The time is exclusive: work of another
//! kind inside is that kind's. What is left is the title's own code (and what
//! it calls that names no kind).
//!
//! Off, a place costs one load of a flag. On, two reads of the processor's
//! time stamp and a few thread-local adds; a job adds its thread's figures to
//! its phase's once, at its end.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// A kind of work of a thread that records a phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// The title's own code, and what it calls that names no kind.
    Title = 0,
    /// The list's state setters: roots, tables, constants, pipeline, targets.
    State,
    /// A draw, a mesh dispatch, a dispatch, an `ExecuteIndirect`, but for what
    /// is below.
    Draw,
    Dispatch,
    Indirect,
    /// `draw::State::bind` but for its tables and what is below.
    Bind,
    /// The stages' table lists (`stage_lists`): those that stand.
    Tables,
    /// A table's list made ([`crate::draw`], `stand`): its entries' slots.
    TableMade,
    /// The records of such a table read together.
    TableRecords,
    /// The staged view of an entry the title's list names for the first time, found or made
    /// (`crate::descriptor::stage::take`).
    FirstViews,
    /// A view's memory made readable (`readable`): texture uses, refreshes.
    Readable,
    /// Direct3D's own calls that set a pipeline or a root signature.
    CardPipeline,
    /// Direct3D's own calls that draw, dispatch or execute indirectly.
    CardDraw,
    Barriers,
    /// Views of its objects the title creates.
    Views,
    /// Constant buffer views the title creates.
    ViewsConstant,
    /// Views of buffers it placed itself.
    ViewsPlaced,
    /// Views of textures it placed itself, and of mip handles.
    ViewsTexture,
    /// Views it copies.
    ViewsCopied,
    /// A list's reset and its close.
    ListEnds,
    /// Copies, clears, queries, values written.
    Copies,
    /// Ray-tracing structures: the layer's part, and Direct3D's builds.
    Structures,
    CardBuild,
    /// Direct3D's answers of a structure's sizes.
    CardSizes,
    /// The view heap's buffer pass.
    HeapPass,
    /// A wait the layer knows of (`crate::stall`): a lock, the card, a
    /// pipeline.
    Wait,
}

pub(crate) const KINDS: usize = 26;
const NAMES: [&str; KINDS] = [
    "title",
    "state",
    "draw",
    "dispatch",
    "indirect",
    "bind",
    "tables",
    "table made",
    "tables' records",
    "views first named",
    "readable",
    "d3d pipeline",
    "d3d draw",
    "barriers",
    "views of objects",
    "views of constants",
    "views of placed buffers",
    "views of placed textures",
    "views copied",
    "list ends",
    "copies",
    "structures",
    "d3d build",
    "d3d sizes",
    "heap pass",
    "wait",
];

/// What is counted of the tables' lists made in a phase
/// (`crate::draw`, `State::stand`), and why one was not made from the list
/// before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Count {
    /// Entries of the lists made, and those taken from the list before.
    Entries = 0,
    Carried,
    /// Lists made from the one before, and those of them with the same words.
    FromBefore,
    Same,
    /// No list stood there; the layout is another; it stood for another list
    /// or part; a slot moved since; the layout names other entries now.
    NoneBefore,
    OtherLayout,
    OtherList,
    Moved,
    OtherNames,
    /// Constants of a table given a view of their own.
    ConstantViews,
    /// The title bound the table it had bound there before.
    SameTable,
    /// Tables of another layout than the one before, whose layout's last list
    /// was kept (`crate::draw`, `SlotTable::turn_to`).
    LayoutKept,
    /// Tables whose list was not kept: how many other layouts were bound at the root slot since the
    /// last of theirs (`SlotTable::look_back`); and those of a layout new there in the title's list.
    LayoutTo7,
    LayoutTo15,
    LayoutTo31,
    LayoutNew,
    /// Entries of lists that went without a stage having read them.
    Unread,
    /// Entries named by their bytes' place in the heap view.
    Bytes,
    /// Views the title's list names for the first time: kept with the title's view or its place, at the slot the
    /// record carries, found by their address, and made.
    FirstKept,
    FirstCarried,
    FirstByAddress,
    FirstMade,
}

pub(crate) const COUNTS: usize = 22;
const COUNT_NAMES: [&str; COUNTS] = [
    "entries",
    "entries carried",
    "lists from the one before",
    "with the same words",
    "none before",
    "other layout",
    "other list",
    "slot moved",
    "other names",
    "constant views",
    "same table bound again",
    "of a layout whose last list was kept",
    "of a layout 4 to 7 back",
    "8 to 15 back",
    "16 to 31 back",
    "new to the slot",
    "entries no stage read",
    "entries of bytes in place",
    "first views kept",
    "first views carried",
    "first views by address",
    "first views made",
];

/// Whether the job this thread is in is counted.
#[inline]
pub(crate) fn counting() -> bool {
    ON.load(Ordering::Relaxed) && mine(|m| m.on)
}

/// Adds `n` to `what` of the job this thread is in.
#[inline]
pub(crate) fn count(what: Count, n: u32) {
    if ON.load(Ordering::Relaxed) {
        mine(|m| {
            if m.on {
                m.counts[what as usize] += n;
            }
        });
    }
}

/// Phases counted apart (as `phasestats`).
const PHASES: usize = 256;
/// Phases the line gives, the longest first, and those behind them that take
/// [`SAID_MS`] a frame, up to [`SAID_MOST`]: the short ones that the title
/// records alone, before and behind the others, are as long for the frame.
const SAID: usize = 8;
const SAID_MS: f64 = 1.5;
const SAID_MOST: usize = 20;

/// Set at the first job with the counters on.
static ON: AtomicBool = AtomicBool::new(false);

/// The processor's time stamp.
#[inline]
fn ticks() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// The cycles this thread ran, in time stamp ticks (Windows counts them with
/// the time stamp).
fn cycles() -> u64 {
    let mut n = 0;
    // SAFETY: the calling thread's own pseudo handle; writes one word.
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime(
            windows_sys::Win32::System::Threading::GetCurrentThread(),
            &mut n,
        )
    };
    n
}

/// A thread's figures of the job it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tally {
    /// In a job.
    on: bool,
    kind: u8,
    /// When the kind began.
    since: u64,
    time: [u64; KINDS],
    times: [u32; KINDS],
    counts: [u32; COUNTS],
}

impl Tally {
    const OFF: Tally = Tally {
        on: false,
        kind: 0,
        since: 0,
        time: [0; KINDS],
        times: [0; KINDS],
        counts: [0; COUNTS],
    };

    /// The kind changes to `kind` at `now`; the one before.
    #[inline]
    fn to(&mut self, kind: u8, now: u64) -> u8 {
        let before = self.kind;
        self.time[before as usize] += now.wrapping_sub(self.since);
        self.since = now;
        self.kind = kind;
        before
    }
}

thread_local! {
    /// Plain data: nothing to drop at the thread's end.
    static MINE: Cell<Tally> = const { Cell::new(Tally::OFF) };
}

/// This thread's tally, changed in place.
#[inline]
fn mine<R>(f: impl FnOnce(&mut Tally) -> R) -> R {
    // SAFETY: the cell is this thread's, and `f` (this module's own few adds)
    // neither keeps the reference nor comes back here.
    MINE.with(|m| f(unsafe { &mut *m.as_ptr() }))
}

/// Until dropped, this thread's work is of the kind given to [`enter`].
pub struct Work(Option<u8>);

impl Drop for Work {
    #[inline]
    fn drop(&mut self) {
        if let Some(before) = self.0 {
            mine(|m| {
                if m.on {
                    m.to(before, ticks());
                }
            });
        }
    }
}

/// This thread's work is `kind` until what this returns is dropped.
#[inline]
pub fn enter(kind: Kind) -> Work {
    if !ON.load(Ordering::Relaxed) {
        return Work(None);
    }
    mine(|m| {
        if !m.on {
            return Work(None);
        }
        m.times[kind as usize] += 1;
        Work(Some(m.to(kind as u8, ticks())))
    })
}

/// A phase's figures since the last line.
struct Slot {
    jobs: AtomicU64,
    wall: AtomicU64,
    ran: AtomicU64,
    time: [AtomicU64; KINDS],
    times: [AtomicU64; KINDS],
    counts: [AtomicU64; COUNTS],
}

static SLOTS: [Slot; PHASES] = [const {
    Slot {
        jobs: AtomicU64::new(0),
        wall: AtomicU64::new(0),
        ran: AtomicU64::new(0),
        time: [const { AtomicU64::new(0) }; KINDS],
        times: [const { AtomicU64::new(0) }; KINDS],
        counts: [const { AtomicU64::new(0) }; COUNTS],
    }
}; PHASES];

/// The thread of each phase's newest job and the job's number on it, for who
/// looks at it from outside ([`recorder`]); 0: none.
static RECORDERS: [AtomicU32; PHASES] = [const { AtomicU32::new(0) }; PHASES];

/// The thread that records phase `id` now, if one does.
pub fn recorder(id: usize) -> Option<u32> {
    RECORDERS
        .get(id)
        .map(|r| r.load(Ordering::Acquire))
        .filter(|&t| t != 0)
}

/// What a job puts aside of the thread's tally until it ends.
pub(crate) struct Began {
    outer: Tally,
    outer_recorder: u32,
    at: u64,
    cycles: u64,
}

/// A job of the phase in slot `slot` begins on this thread.
pub(crate) fn job_start(slot: usize) -> Began {
    ON.store(true, Ordering::Relaxed);
    // SAFETY: a plain query.
    let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let outer_recorder = RECORDERS[slot].swap(thread, Ordering::AcqRel);
    let cycles = cycles();
    let at = ticks();
    let outer = mine(|m| {
        if m.on {
            m.to(m.kind, at);
        }
        std::mem::replace(
            m,
            Tally {
                on: true,
                since: at,
                ..Tally::OFF
            },
        )
    });
    Began {
        outer,
        outer_recorder,
        at,
        cycles,
    }
}

/// The job [`job_start`] gave ends.
pub(crate) fn job_end(slot: usize, began: Began) {
    let at = ticks();
    let ran = cycles().wrapping_sub(began.cycles);
    RECORDERS[slot].store(began.outer_recorder, Ordering::Release);
    let job = mine(|m| {
        m.to(0, at);
        std::mem::replace(
            m,
            Tally {
                since: at,
                ..began.outer
            },
        )
    });
    let s = &SLOTS[slot];
    let add = |a: &AtomicU64, n: u64| {
        if n != 0 {
            a.fetch_add(n, Ordering::Relaxed);
        }
    };
    add(&s.jobs, 1);
    add(&s.wall, at.wrapping_sub(began.at));
    add(&s.ran, ran);
    for k in 0..KINDS {
        add(&s.time[k], job.time[k]);
        add(&s.times[k], u64::from(job.times[k]));
    }
    for (total, n) in s.counts.iter().zip(job.counts) {
        add(total, u64::from(n));
    }
}

/// A phase's figures of a line, in ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sum {
    pub id: usize,
    pub wall: u64,
    pub ran: u64,
    pub time: [u64; KINDS],
    pub times: [u64; KINDS],
    pub counts: [u64; COUNTS],
}

/// The line of `sums` over `frames` frames, with `per_ms` ticks to the
/// millisecond.
pub(crate) fn text(sums: &[Sum], frames: u64, per_ms: f64) -> String {
    use std::fmt::Write as _;
    let n = frames.max(1) as f64;
    let ms = |t: u64| t as f64 / per_ms / n;
    let mut s = String::from("phase work per frame (ms x times):");
    for p in sums {
        let _ = write!(
            s,
            " [{}] {:.2} ms, off the processor {:.2};",
            p.id,
            ms(p.wall),
            ms(p.wall.saturating_sub(p.ran))
        );
        let mut by: Vec<usize> = (0..KINDS)
            .filter(|&k| p.time[k] != 0 || p.times[k] != 0)
            .collect();
        by.sort_by_key(|&k| std::cmp::Reverse(p.time[k]));
        for (i, k) in by.into_iter().enumerate() {
            let _ = write!(
                s,
                "{} {} {:.2}",
                if i == 0 { "" } else { "," },
                NAMES[k],
                ms(p.time[k])
            );
            if p.times[k] != 0 {
                let _ = write!(s, " x{:.0}", p.times[k] as f64 / n);
            }
        }
        let counted: Vec<String> =
            (0..COUNTS).filter(|&k| p.counts[k] != 0).map(|k| format!("{} {:.0}", COUNT_NAMES[k], p.counts[k] as f64 / n)).collect();
        if !counted.is_empty() {
            let _ = write!(s, " (tables made: {})", counted.join(", "));
        }
        s.push(';');
    }
    if s.ends_with(';') {
        s.pop();
    }
    s
}

/// How many of `sums`, the longest first, the line gives.
fn said(sums: &[Sum], frames: u64, per_ms: f64) -> usize {
    let long = SAID_MS * per_ms * frames as f64;
    sums.iter().take_while(|s| s.wall as f64 >= long).count().max(SAID)
}

/// Time stamp ticks to the millisecond, measured since the first call.
fn per_ms() -> f64 {
    static START: std::sync::OnceLock<(std::time::Instant, u64)> = std::sync::OnceLock::new();
    let (at, from) = *START.get_or_init(|| (std::time::Instant::now(), ticks()));
    if at.elapsed().as_millis() < 100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    ticks().wrapping_sub(from) as f64 / (at.elapsed().as_secs_f64() * 1e3)
}

/// The longest phases of the last line, the longest first (`u32::MAX`: none).
static LONGEST: [AtomicU32; 2] = [const { AtomicU32::new(u32::MAX) }; 2];

/// The two longest phases of the last line.
pub fn longest() -> [Option<usize>; 2] {
    LONGEST.each_ref().map(|l| {
        Some(l.load(Ordering::Relaxed))
            .filter(|&l| l != u32::MAX)
            .map(|l| l as usize)
    })
}

/// With `phasestats`' line: the figures of the [`SAID`] longest phases over
/// its `frames`.
pub(crate) fn report(frames: u64) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let take = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    let mut sums: Vec<Sum> = SLOTS
        .iter()
        .enumerate()
        .filter(|(_, s)| take(&s.jobs) != 0)
        .map(|(id, s)| Sum {
            id,
            wall: take(&s.wall),
            ran: take(&s.ran),
            time: s.time.each_ref().map(take),
            times: s.times.each_ref().map(take),
            counts: s.counts.each_ref().map(take),
        })
        .collect();
    sums.sort_by_key(|s| std::cmp::Reverse(s.wall));
    sums.truncate(SAID_MOST);
    for (l, at) in LONGEST.iter().zip(0..) {
        l.store(
            sums.get(at).map_or(u32::MAX, |s| s.id as u32),
            Ordering::Relaxed,
        );
    }
    if frames != 0 && !sums.is_empty() {
        let per_ms = per_ms();
        sums.truncate(said(&sums, frames, per_ms));
        tracing::info!("{}", text(&sums, frames, per_ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_inside_another_takes_its_time_from_it() {
        let mut m = Tally {
            on: true,
            since: 100,
            ..Tally::OFF
        };
        let before = m.to(Kind::Draw as u8, 130);
        assert_eq!(before, Kind::Title as u8);
        let draw = m.to(Kind::Bind as u8, 150);
        m.to(draw, 190);
        m.to(before, 200);
        m.to(0, 260);
        assert_eq!(m.time[Kind::Title as usize], 30 + 60);
        assert_eq!(m.time[Kind::Draw as usize], 20 + 10);
        assert_eq!(m.time[Kind::Bind as usize], 40);
        assert_eq!(m.time.iter().sum::<u64>(), 160, "every tick has one kind");
    }

    #[test]
    fn a_job_inside_another_leaves_the_outer_ones_kinds_as_they_were() {
        // (slots no other test and no phase uses)
        let (a, b) = (251, 252);
        assert!(!MINE.get().on);
        let outer = job_start(a);
        let bind = enter(Kind::Bind);
        let inner = job_start(b);
        assert_eq!(recorder(b), recorder(a));
        {
            let _draw = enter(Kind::Draw);
            let _bind = enter(Kind::Bind);
        }
        job_end(b, inner);
        assert_eq!(recorder(b), None);
        assert_eq!(
            MINE.get().kind,
            Kind::Bind as u8,
            "the outer job goes on in its kind"
        );
        drop(bind);
        assert_eq!(MINE.get().kind, Kind::Title as u8);
        job_end(a, outer);
        assert!(!MINE.get().on);
        let times = |slot: usize, k: Kind| SLOTS[slot].times[k as usize].load(Ordering::Relaxed);
        assert_eq!((times(a, Kind::Bind), times(a, Kind::Draw)), (1, 0));
        assert_eq!((times(b, Kind::Bind), times(b, Kind::Draw)), (1, 1));
        // Each job's kinds add up to its time, the outer one's without the inner one's.
        for slot in [a, b] {
            let s = &SLOTS[slot];
            let kinds: u64 = s.time.iter().map(|t| t.load(Ordering::Relaxed)).sum();
            assert!(kinds <= s.wall.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn outside_a_job_nothing_is_counted() {
        ON.store(true, Ordering::Relaxed);
        let w = enter(Kind::Wait);
        assert!(w.0.is_none());
        drop(w);
        assert_eq!(MINE.get(), Tally::OFF);
    }

    #[test]
    fn a_thread_that_sleeps_is_off_the_processor() {
        let (wall, ran) = (ticks(), cycles());
        std::thread::sleep(std::time::Duration::from_millis(30));
        let (wall, ran) = (ticks() - wall, cycles() - ran);
        assert!(ran * 4 < wall, "ran {ran} of {wall}");
    }

    #[test]
    fn the_line_reads() {
        let mut sum = Sum {
            id: 1,
            wall: 4_000,
            ran: 3_000,
            ..Sum::default()
        };
        sum.time[Kind::Title as usize] = 1_000;
        sum.time[Kind::Draw as usize] = 3_000;
        sum.times[Kind::Draw as usize] = 8;
        sum.counts[Count::Entries as usize] = 30;
        sum.counts[Count::SameTable as usize] = 4;
        assert_eq!(
            text(&[sum], 2, 100.0),
            "phase work per frame (ms x times): [1] 20.00 ms, off the processor 5.00; draw 15.00 x4, title 5.00 \
             (tables made: entries 15, same table bound again 2)"
        );
    }

    #[test]
    fn the_line_has_the_long_ones_and_eight_at_least() {
        let sums = |walls: &[u64]| walls.iter().map(|&wall| Sum { wall, ..Sum::default() }).collect::<Vec<_>>();
        // 100 ticks a millisecond, 10 frames: 1,500 ticks are 1.5 ms a frame.
        assert_eq!(said(&sums(&[9_000; 3]), 10, 100.0), 8, "the line cuts nothing it has not");
        assert_eq!(said(&sums(&[1_499; 12]), 10, 100.0), 8);
        let mut long = vec![1_500; 11];
        long.push(1_499);
        assert_eq!(said(&sums(&long), 10, 100.0), 11);
    }

    #[test]
    fn every_kind_has_a_name() {
        assert_eq!(Kind::Wait as usize + 1, KINDS);
        assert!(NAMES.iter().all(|n| !n.is_empty()));
        assert_eq!(Count::FirstMade as usize + 1, COUNTS);
    }
}
