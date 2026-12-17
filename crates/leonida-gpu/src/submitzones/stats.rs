//! Where the submit path's CPU time goes, in every build
//! (`LEONIDA_SUBMIT_STATS=1`, off by default): with the logged report, every
//! 5 s, a line of the milliseconds a frame in each stage of a submission and
//! each place around one ([`Place`]), and how often each was entered; first
//! those the frame line counts as "preparing", then the rest.
//!
//! A stage's time is its own: what is spent in a place entered inside it is
//! that place's. The host calls and the waits made in a stage are part of
//! its time and said beside it. The waits for the submission lock are the
//! stage `lock` (in a submission) and the line's end (outside one). A second
//! line has parts of stages ([`Part`]) with how many things they were of.
//!
//! Off, each place is one test of a bool. On, a place entered or left and a
//! host call take two clock reads each.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use super::{Kind, Place};

/// Whether the times are taken (`LEONIDA_SUBMIT_STATS=1`).
#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_SUBMIT_STATS"))
}

/// The places, with what the line calls them; first the stages the frame
/// line counts as preparing.
const PREPARING: [(Place, &str); 23] = [
    (Place::AskOnce, "write-watch asking"),
    (Place::Steps, "steps"),
    (Place::Preludes, "preludes"),
    (Place::Flush, "flushes"),
    (Place::Snapshots, "snapshots"),
    (Place::PiecesSend, "pieces"),
    (Place::TextureSend, "texture slots due"),
    (Place::MipsTake, "mips: ops taken"),
    (Place::MipsOrder, "mips: queue's order"),
    (Place::MipsList, "mips: list opened"),
    (Place::MipsRecord, "mips: recorded"),
    (Place::MipsExecute, "mips: sent"),
    (Place::MipsSlots, "mips: slots"),
    (Place::DrainList, "drain: list opened"),
    (Place::DrainRecord, "drain: recorded"),
    (Place::DrainExecute, "drain: sent"),
    (Place::DrainSlots, "drain: slots"),
    (Place::OpenObjects, "open buffer objects"),
    (Place::SmallSend, "copies to the copy queue"),
    (Place::CopySignal, "copy signal"),
    (Place::Tiles, "tile mappings"),
    (Place::CardBefore, "card copies"),
    (Place::SendsSignal, "sends' signal"),
];
const REST: [(Place, &str); 16] = [
    (Place::Lock, "lock"),
    (Place::Sweep, "sweep"),
    (Place::Plan, "plan"),
    (Place::Blocked, "blocked by flights"),
    (Place::Begin, "beginning"),
    (Place::Touch, "what the lists touch"),
    (Place::Execute, "execute"),
    (Place::After, "after the send"),
    (Place::Sync, "waited-for submissions"),
    (Place::Queue, "title's ExecuteCommandLists"),
    (Place::Join, "joining the flights"),
    (Place::Most, "lists in the air"),
    (Place::Land, "landing"),
    (Place::Present, "present"),
    (Place::Signal, "title's Signal"),
    (Place::Release, "release_held"),
];
/// One more than the last place's number.
const PLACES: usize = Place::FrameWait as usize + 1;
/// A host call or wait outside every place.
const NOWHERE: usize = PLACES;

/// Nanoseconds in each place, and how often it was entered.
static PLACE: [[AtomicU64; 2]; PLACES] = [const { [const { AtomicU64::new(0) }; 2] }; PLACES];
/// Per place, nanoseconds and number of the calls and waits inside it, by
/// [`Kind`].
static CALLS: [[[AtomicU64; 2]; 3]; PLACES + 1] = [const { [const { [const { AtomicU64::new(0) }; 2] }; 3] }; PLACES + 1];

thread_local! {
    /// The place this thread is in and since when its time is not counted.
    static CLOCK: Cell<Option<(Place, Instant)>> = const { Cell::new(None) };
}

fn add(counts: &[AtomicU64; 2], ns: u64, n: u64) {
    counts[0].fetch_add(ns, Relaxed);
    counts[1].fetch_add(n, Relaxed);
}

/// The time since the last count goes to the place this thread is in, and
/// it is in `next` from `now` on.
fn turn(next: Option<Place>, now: Instant) -> Option<Place> {
    let before = CLOCK.replace(next.map(|place| (place, now)));
    if let Some((place, since)) = before {
        add(&PLACE[place as usize], now.saturating_duration_since(since).as_nanos() as u64, 0);
    }
    before.map(|(place, _)| place)
}

/// The place a place entered interrupts.
pub(crate) struct Outer(Option<Place>);

pub(crate) fn enter(place: Place) -> Outer {
    PLACE[place as usize][1].fetch_add(1, Relaxed);
    Outer(turn(Some(place), Instant::now()))
}

pub(crate) fn leave(outer: Outer) {
    turn(outer.0, Instant::now());
}

pub(crate) fn to(place: Place) {
    PLACE[place as usize][1].fetch_add(1, Relaxed);
    turn(Some(place), Instant::now());
}

/// A host call or wait, counted when it goes.
pub(crate) struct Call(Kind, usize, Instant);

impl Call {
    pub(crate) fn begin(kind: Kind) -> Self {
        let place = CLOCK.get().map_or(NOWHERE, |(place, _)| place as usize);
        Self(kind, place, Instant::now())
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        add(&CALLS[self.1][self.0 as usize], self.2.elapsed().as_nanos() as u64, 1);
    }
}

/// Parts of stages, with a number of things.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    /// The mip handles' sends: textures asked for (made if nobody has yet),
    /// barriers, uploads' and card copies' levels.
    MipTextures,
    MipBarriers,
    MipUploads,
    MipCopies,
    /// The drain of texture events: its uploads, barriers included.
    DrainUploads,
    /// Upload buffers made, on every thread.
    UploadBuffers,
}

const PARTS: [(Part, &str); 6] = [
    (Part::MipTextures, "mips' textures"),
    (Part::MipBarriers, "mips' barriers"),
    (Part::MipUploads, "mips' levels uploaded"),
    (Part::MipCopies, "mips' levels copied on the card"),
    (Part::DrainUploads, "drain's uploads"),
    (Part::UploadBuffers, "upload buffers made (every thread)"),
];
static PART: [[AtomicU64; 2]; PARTS.len()] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS.len()];

/// A part under way, of `n` things, until it goes.
pub(crate) struct Parted(Option<(Part, u64, Instant)>);

#[inline]
pub(crate) fn part(part: Part, n: usize) -> Parted {
    Parted(on().then(|| (part, n as u64, Instant::now())))
}

impl Drop for Parted {
    fn drop(&mut self) {
        if let Some((part, n, at)) = self.0.take() {
            add(&PART[part as usize], at.elapsed().as_nanos() as u64, n);
        }
    }
}

/// Milliseconds a frame and times a frame, since the last line.
fn taken(counts: &[AtomicU64; 2], frames: f64) -> (f64, f64) {
    (counts[0].swap(0, Relaxed) as f64 / 1e6 / frames, counts[1].swap(0, Relaxed) as f64 / frames)
}

/// `named` with their times, the longest first; those under 5 us a frame are
/// left out. Their sum too (all of them).
fn text(named: Vec<(&str, (f64, f64), [(f64, f64); 3])>) -> (f64, String) {
    let sum = named.iter().map(|n| n.1.0).sum();
    let mut shown: Vec<_> = named.into_iter().filter(|n| n.1.0 >= 0.005).collect();
    shown.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let parts: Vec<String> = shown
        .iter()
        .map(|(name, (ms, times), [landings, _, host])| {
            let mut s = format!("{name} {ms:.2} x{times:.1}");
            let inside: Vec<String> = [("host calls", host), ("waits", landings)]
                .iter()
                .filter(|(_, c)| c.0 >= 0.005)
                .map(|(what, c)| format!("{what} {:.2} x{:.1}", c.0, c.1))
                .collect();
            if !inside.is_empty() {
                s += &format!(" ({})", inside.join(", "));
            }
            s
        })
        .collect();
    (sum, if parts.is_empty() { "nothing".into() } else { parts.join("; ") })
}

/// With the logged report, over `frames` frames.
pub(crate) fn line(frames: f64) {
    if !on() || frames <= 0.0 {
        return;
    }
    let of = |places: &[(Place, &'static str)]| {
        let one = |&(place, name): &(Place, &'static str)| {
            let calls = std::array::from_fn(|k| taken(&CALLS[place as usize][k], frames));
            (name, taken(&PLACE[place as usize], frames), calls)
        };
        text(places.iter().map(one).collect())
    };
    let ((preparing, stages), (_, rest)) = (of(&PREPARING), of(&REST));
    let outside: [(f64, f64); 3] = std::array::from_fn(|k| taken(&CALLS[NOWHERE][k], frames));
    tracing::info!(
        "submission stages per frame (ms x times) over {frames:.0} frames: preparing {preparing:.2} ms: {stages}; the rest: \
         {rest}; outside every place: the submission lock {:.2} x{:.1}, host calls {:.2} x{:.1}",
        outside[Kind::Lock as usize].0,
        outside[Kind::Lock as usize].1,
        outside[Kind::Host as usize].0,
        outside[Kind::Host as usize].1,
    );
    let parts: Vec<String> = PARTS
        .iter()
        .map(|&(part, name)| {
            let (ms, n) = taken(&PART[part as usize], frames);
            format!("{name} {ms:.2} x{n:.1}")
        })
        .collect();
    tracing::info!("submission stages, parts per frame (ms x things): {}", parts.join("; "));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_is_said_once() {
        let mut seen = [0; PLACES];
        for (place, _) in PREPARING.iter().chain(&REST) {
            seen[*place as usize] += 1;
        }
        // The title's sleeps are no work of a submission.
        seen[Place::Wait as usize] += 1;
        seen[Place::FrameWait as usize] += 1;
        assert!(seen.iter().all(|&n| n == 1), "{seen:?}");
        for (i, (part, _)) in PARTS.iter().enumerate() {
            assert_eq!(*part as usize, i);
        }
    }

    /// A place's time is its own, and the one it interrupts goes on.
    #[test]
    fn a_place_inside_a_stage_is_not_the_stages_time() {
        // Places no other test enters.
        let ns = |place: Place| PLACE[place as usize][0].load(Relaxed);
        let before = [ns(Place::Plan), ns(Place::Land)];
        let start = Instant::now();
        let ms = |n: u64| start + std::time::Duration::from_millis(n);
        CLOCK.set(None);
        assert_eq!(turn(Some(Place::Plan), ms(0)), None);
        assert_eq!(turn(Some(Place::Land), ms(10)), Some(Place::Plan));
        assert_eq!(turn(Some(Place::Plan), ms(40)), Some(Place::Land));
        assert_eq!(turn(None, ms(45)), Some(Place::Plan));
        assert_eq!([ns(Place::Plan) - before[0], ns(Place::Land) - before[1]], [15_000_000, 30_000_000]);
        assert!(CLOCK.get().is_none());
    }

    #[test]
    fn the_longest_comes_first_and_the_smallest_is_left_out() {
        let none = [(0.0, 0.0); 3];
        let (sum, said) = text(vec![
            ("a", (0.5, 2.0), none),
            ("b", (0.001, 9.0), none),
            ("c", (2.0, 1.0), [(0.25, 1.0), (0.0, 0.0), (1.5, 3.0)]),
        ]);
        assert!((sum - 2.501).abs() < 1e-9);
        assert_eq!(said, "c 2.00 x1.0 (host calls 1.50 x3.0, waits 0.25 x1.0); a 0.50 x2.0");
        assert_eq!(text(Vec::new()).1, "nothing");
    }
}
