//! Tables that would come out as they stand are not filled again (`docs/PC_RENDER.md`, "Tables that stay").
//!
//! Before the picture is shown the engine fills ten small volumes in every frame: how each light is brought to what the screen can show, and the curves of up
//! to eight places. Eight of those curves and the one for the screen are made of numbers alone, which hardly ever change: the same texels are worked out over
//! and over. So what such a program is given is kept beside the volume it filled, byte for byte. When the next dispatch is given the same, and nobody opened
//! the volume for writing but for that dispatch, it is left out.
//!
//! The engine opens each of them once a frame, right in front of its dispatch. Whoever else writes one has it opened as well, and then it is filled again. All
//! are filled again every [`MOST`] frames besides, so that nothing we do not know of stays for longer than some seconds.
//!
//! `LEONIDA_NATIVE_TABLES_STAY=0`: all are filled in every frame, as the engine has it.
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// So often in a row one is left out at most.
const MOST: u32 = 240;
/// Bytes of a raw view that are compared, at most. (The numbers for the screen are some hundreds.)
pub(super) const BYTES: u64 = 4096;

/// A compute program that fills a volume from its constants, and from a raw view if it has one. Nothing else goes into a texel but its own place. All are
/// entries of the second table.
#[derive(Debug)]
pub(super) struct Fills {
    program: u64,
    /// Where its constants are, and the bytes of them it can read.
    pub(super) constants: (u32, Range<u64>),
    pub(super) bytes: Option<u32>,
    pub(super) volume: u32,
}

/// (Read in the programs of the pack: every view they name, and every row of constants.)
static ALL: [Fills; 3] = [
    // A curve that changes nothing: how many texels a side has, and one divided by that.
    Fills { program: 0x0560_ac64_6b35_8460, constants: (1, 0x720..0x728), bytes: None, volume: 0 },
    // The curve of a place.
    Fills { program: 0x497f_59fd_986a_aebb, constants: (1, 0..0x730), bytes: None, volume: 0 },
    // What the screen shows of each light.
    Fills { program: 0xc381_deae_d1ad_b29e, constants: (2, 0..0x30), bytes: Some(0), volume: 1 },
];

/// What that program fills, if it is one of them.
pub(super) fn fills(program: Option<u64>) -> Option<&'static Fills> {
    ALL.iter().find(|f| Some(f.program) == program)
}

/// Whether one may stand as it is. (Asked for each dispatch: who fills a volume has it opened first, so one filled without a mark meanwhile is filled again.)
pub(super) fn stay() -> bool {
    super::ab::ab_on!("LEONIDA_NATIVE_TABLES_STAY")
}

/// What a texture was filled with last.
#[derive(Default)]
pub(super) struct Mark {
    /// How often somebody had it opened who writes.
    opened: AtomicU32,
    last: Mutex<Last>,
}

#[derive(Default)]
struct Last {
    /// All that went into it. Empty: nobody knows.
    from: Vec<u8>,
    opened: u32,
    left_out: u32,
}

impl Mark {
    fn last(&self) -> MutexGuard<'_, Last> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Somebody who writes it has it opened.
    pub(super) fn opens(&self) {
        self.opened.fetch_add(1, Relaxed);
    }

    /// Whether it holds what a dispatch that is given `from` would put there. If not, it is unknown what it holds until [`Self::filled`].
    pub(super) fn holds(&self, from: &[u8]) -> bool {
        let (opened, mut last) = (self.opened.load(Relaxed), self.last());
        let holds = !from.is_empty() && last.from == from && opened.wrapping_sub(last.opened) <= 1 && last.left_out < MOST;
        last.opened = opened;
        if holds {
            last.left_out += 1;
        } else {
            last.from.clear();
        }
        holds
    }

    /// A dispatch that was given `from` is in the list.
    pub(super) fn filled(&self, from: &[u8]) {
        let mut last = self.last();
        last.from.clear();
        last.from.extend_from_slice(from);
        (last.opened, last.left_out) = (self.opened.load(Relaxed), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_filled_again_when_anything_of_it_is_another() {
        let mark = Mark::default();
        let frame = |mark: &Mark, from: &[u8]| {
            mark.opens();
            let holds = mark.holds(from);
            if !holds {
                mark.filled(from);
            }
            holds
        };
        assert_eq!([b"a", b"a", b"b", b"b", b"a", b"a"].map(|from| frame(&mark, from)), [false, true, false, true, false, true]);
        // (Somebody else wrote it in between.)
        mark.opens();
        assert_eq!([b"a", b"a"].map(|from| frame(&mark, from)), [false, true]);
        // (It was to be filled, but that dispatch never came into a list.)
        mark.opens();
        assert!(!mark.holds(b"c"));
        assert_eq!([b"a", b"a"].map(|from| frame(&mark, from)), [false, true]);
        // (What nobody could read says nothing.)
        mark.filled(&[]);
        assert!(!mark.holds(&[]));
    }

    #[test]
    fn a_table_is_filled_every_few_seconds_whatever_is_known() {
        let mark = Mark::default();
        mark.filled(b"a");
        let held = (0..2 * MOST + 2).filter(|_| mark.holds(b"a") || { mark.filled(b"a"); false }).count();
        assert_eq!(held, 2 * MOST as usize);
    }

    #[test]
    fn only_those_programs_are_looked_at() {
        assert!(fills(None).is_none() && fills(Some(0xc0de)).is_none());
        // (The curves of a place that takes its own from a file are none of them: they read a texture.)
        assert!(fills(Some(0xf76d_0645_aef6_5f3a)).is_none());
        assert!(ALL.iter().all(|f| f.constants.1.end % 4 == 0 && f.constants.1.start % 4 == 0 && !f.constants.1.is_empty()));
    }
}
