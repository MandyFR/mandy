//! Two lines of the log about one pair of programs: when it is first drawn, and that the game went on ten frames later.
//!
//! In 20 of 21 reports of a lost NVIDIA card that name the list it was at, that list holds the mesh program [`MESH`] with the
//! pixel program [`PIXEL`], and all 20 are GeForce RTX 50 cards. Where the report says for how long the pair had been in use, it
//! was no frame at all, seven times of seven. That reads two ways: its first use is what the card fails at, or every use, for
//! then there never is a second. A log of a card that drew it and went on tells them apart, and nothing said so: what the
//! log and the pipeline books name was asked for or made, not drawn.
//!
//! On every card that draws it, once a run. An RTX 50 leaves [`MESH`] out by itself (`crate::shells`): neither line comes there
//! then. A mesh draw asks its pipeline one flag, set when the title made it.
// (Origin: written for Mandy.)

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const MESH: &str = "6ce785f9a3e65af2";
const PIXEL: &str = "a5650efaef2741c6";

/// The second line comes so many frames after the first: more than are ever recorded ahead of the card.
const LATER: u64 = 10;

/// Whether a pipeline of `programs` (stage and hash of each) is the pair's.
pub(crate) fn is_pair<'a>(programs: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    let (mut mesh, mut pixel) = (false, false);
    for (stage, hash) in programs {
        mesh |= stage == "mesh" && hash.eq_ignore_ascii_case(MESH);
        pixel |= stage == "pixel" && hash.eq_ignore_ascii_case(PIXEL);
    }
    mesh && pixel
}

/// The frame of the first draw, or one of these two.
const NOT_YET: u64 = u64::MAX;
const TOLD: u64 = u64::MAX - 1;

struct Pair {
    first: AtomicU64,
    draws: AtomicU64,
}

impl Pair {
    const fn new() -> Self {
        Self { first: AtomicU64::new(NOT_YET), draws: AtomicU64::new(0) }
    }

    /// A draw of the pair is recorded in frame `frame`: whether it is the first.
    fn drawn(&self, frame: u64) -> bool {
        if self.first.load(Relaxed) == TOLD {
            return false;
        }
        self.draws.fetch_add(1, Relaxed);
        self.first.compare_exchange(NOT_YET, frame, Relaxed, Relaxed).is_ok()
    }

    /// Frame `frame` begins: the first draw's frame and the draws since, once, [`LATER`] frames after it.
    #[inline]
    fn begins(&self, frame: u64) -> Option<(u64, u64)> {
        let first = self.first.load(Relaxed);
        if first >= TOLD || frame < first.saturating_add(LATER) {
            return None;
        }
        self.first.compare_exchange(first, TOLD, Relaxed, Relaxed).ok()?;
        Some((first, self.draws.load(Relaxed)))
    }
}

static PAIR: Pair = Pair::new();

/// A draw of the pair is recorded.
#[cold]
#[inline(never)]
pub(crate) fn drawn(indirect: bool) {
    let frame = crate::frame::current();
    if PAIR.drawn(frame) {
        // (Before the list is sent. `crate::firstalone` notes it as well, but only what goes to the card alone.)
        crate::shells::first_goes(MESH);
        tracing::info!(frame, indirect, "programs {MESH} and {PIXEL} drawn for the first time in this run (lost RTX 50 cards were at this draw)");
    }
}

/// A frame of the title's begins.
#[inline]
pub(crate) fn frame_begins(frame: u64) {
    if let Some((first, draws)) = PAIR.begins(frame) {
        // (Not through earlier by this: another first draw may be on the card alone just now, and its note is the same one.)
        crate::shells::first_ran(MESH, frame);
        tracing::info!(frame, first, draws, "programs {MESH} and {PIXEL}: {LATER} frames after their first draw the game goes on");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_both_programs_at_their_stages() {
        let is = |programs: &[(&'static str, &'static str)]| is_pair(programs.iter().copied());
        assert!(is(&[("mesh", MESH), ("pixel", PIXEL)]) && is(&[("pixel", PIXEL), ("mesh", MESH)]));
        assert!(is(&[("mesh", "6CE785F9A3E65AF2"), ("pixel", PIXEL)]));
        assert!(!is(&[("mesh", MESH)]) && !is(&[("pixel", PIXEL)]) && !is(&[]));
        assert!(!is(&[("mesh", MESH), ("pixel", "00000000000f3a11")]), "the mesh program has other partners");
        assert!(!is(&[("vertex", MESH), ("pixel", PIXEL)]));
    }

    #[test]
    fn each_line_is_said_once() {
        let pair = Pair::new();
        assert_eq!(pair.begins(5_000), None, "nothing is drawn yet");
        assert!(pair.drawn(700));
        assert!(!pair.drawn(700) && !pair.drawn(703));
        assert_eq!(pair.begins(701), None);
        assert_eq!(pair.begins(709), None);
        // (A frame may be begun without this being asked.)
        assert_eq!(pair.begins(712), Some((700, 3)));
        assert_eq!(pair.begins(713), None);
        assert!(!pair.drawn(900), "and the first is not said again");
        assert_eq!(pair.begins(2_000), None);
    }

    /// Behind the draw itself, so that one that was left out is not told of: the direct one and the indirect one.
    #[test]
    fn it_is_told_of_where_the_card_is_asked() {
        let text = include_str!("draw.rs").replace("\r\n", "\n");
        for (from, to, draw, told) in [
            ("pub(crate) fn dispatch_mesh(", "\n    fn roots_ref(", "DispatchMesh(x, 1, 1)", "crate::pairdrawn::drawn(false)"),
            ("pub(crate) fn execute_indirect(", "\n/// The thread groups that hold `threads`", "ExecuteIndirect(\n", "crate::pairdrawn::drawn(true)"),
        ] {
            let body = text.split_once(from).expect("the function").1.split_once(to).expect("its end").0;
            let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("`{what}`"));
            assert_eq!(body.matches(told).count(), 1, "{from}");
            assert!(at(draw) < at(told), "{from}");
        }
    }
}
