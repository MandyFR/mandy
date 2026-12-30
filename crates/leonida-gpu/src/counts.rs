//! The counts the recording threads add to at every draw, every table's
//! constants and every view a list makes: some 25,000 a frame, for the log's
//! figures alone.
//!
//! A total every thread adds to is a line of memory they pass between them:
//! an add takes 5 ns on one thread, 60 on four at once and 120 on eight. So a
//! thread adds to counts of its own, and these go to the totals
//! [`TOGETHER`] adds at a time (`LEONIDA_COUNTS_TOGETHER`, on; `0`: each at
//! once, as before). A total is short of what the threads still hold, under
//! that many adds each; the next figure has them.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What is counted; the total of each is in [`TOTALS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Of {
    /// Draws and dispatches run on the host (`crate::draw`).
    Drawn,
    Dispatched,
    /// Constants of the title's tables read in the fed heap where they lie,
    /// and filled on the processor.
    ConstantsInPlace,
    ConstantsFilled,
    /// Raw views of tables' constants a list used again, and made.
    RawAgain,
    RawMade,
    /// Views of the fed heap's bytes a list used again.
    ByteViewsAgain,
    /// Title slots written with a placed texture's view, and with a texture
    /// object's.
    PlacedTextureSlots,
    ObjectTextureSlots,
    /// The first of `crate::host::CARD_CONSTANTS`; the others follow
    /// ([`card_constants`]).
    CardConstants,
}

const CARD: usize = 12;
const COUNTS: usize = Of::CardConstants as usize + CARD;

/// The total of each, in [`Of`]'s order.
static TOTALS: [&AtomicU64; COUNTS] = {
    use crate::descriptor::host::{OBJECT_TEXTURE_SLOTS, PLACED_TEXTURE_SLOTS};
    use crate::draw::{BYTE_VIEWS_AGAIN, DISPATCHED, DRAWN, rawviews};
    use crate::host::{CARD_CONSTANTS as C, CONSTANTS_IN_PLACE};
    [
        &DRAWN,
        &DISPATCHED,
        &CONSTANTS_IN_PLACE,
        &rawviews::CONSTANTS_FILLED,
        &rawviews::TABLE_CONST_RAW_HITS,
        &rawviews::TABLE_CONST_RAW_MADE,
        &BYTE_VIEWS_AGAIN,
        &PLACED_TEXTURE_SLOTS,
        &OBJECT_TEXTURE_SLOTS,
        &C[0],
        &C[1],
        &C[2],
        &C[3],
        &C[4],
        &C[5],
        &C[6],
        &C[7],
        &C[8],
        &C[9],
        &C[10],
        &C[11],
    ]
};

/// Adds a thread makes to counts of its own before it adds them to the
/// totals.
const TOGETHER: u32 = 256;

struct Local {
    counts: [Cell<u32>; COUNTS],
    adds: Cell<u32>,
}

thread_local! {
    /// Plain data: nothing to drop at the thread's end.
    static LOCAL: Local = const { Local { counts: [const { Cell::new(0) }; COUNTS], adds: Cell::new(0) } };
}

/// One more of `what`.
#[inline]
pub(crate) fn add(what: Of) {
    add_at(what as usize, crate::perf_flags::counts_together());
}

/// One more in `crate::host::CARD_CONSTANTS[which]`.
#[inline]
pub(crate) fn card_constants(which: usize) {
    debug_assert!(which < CARD);
    add_at(Of::CardConstants as usize + which, crate::perf_flags::counts_together());
}

#[inline]
fn add_at(at: usize, together: bool) {
    if !together {
        TOTALS[at].fetch_add(1, Relaxed);
        return;
    }
    LOCAL.with(|l| {
        let mine = &l.counts[at];
        mine.set(mine.get() + 1);
        let adds = l.adds.get() + 1;
        l.adds.set(adds);
        if adds == TOGETHER {
            tell(l);
        }
    });
}

/// For tests: how many of `what` this thread counted and has not told yet.
#[cfg(test)]
pub(crate) fn here(what: Of) -> u32 {
    LOCAL.with(|l| l.counts[what as usize].get())
}

/// Adds this thread's counts to the totals.
#[cold]
fn tell(l: &Local) {
    l.adds.set(0);
    for (total, mine) in TOTALS.iter().zip(&l.counts) {
        let n = mine.replace(0);
        if n != 0 {
            total.fetch_add(n.into(), Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each count has a total of its own, and the twelve of the card's
    /// constants are in order.
    #[test]
    fn no_two_counts_share_a_total() {
        let at: std::collections::BTreeSet<usize> = TOTALS.iter().map(|&t| std::ptr::from_ref(t) as usize).collect();
        assert_eq!(at.len(), COUNTS);
        for (i, card) in crate::host::CARD_CONSTANTS.iter().enumerate() {
            assert!(std::ptr::eq(TOTALS[Of::CardConstants as usize + i], card), "{i}");
        }
        assert!(std::ptr::eq(TOTALS[Of::Drawn as usize], &crate::draw::DRAWN));
        assert!(std::ptr::eq(TOTALS[Of::Dispatched as usize], &crate::draw::DISPATCHED));
        assert!(std::ptr::eq(TOTALS[Of::ConstantsInPlace as usize], &crate::host::CONSTANTS_IN_PLACE));
    }

    /// What several threads count comes out whole once each has told its
    /// last, and no thread holds back as much as it tells at once.
    #[test]
    fn nothing_counted_is_lost() {
        // (A reason no test's constants have: the total is this test's.)
        const WHICH: usize = 11;
        const EACH: u32 = 10 * TOGETHER + 77;
        let total = &crate::host::CARD_CONSTANTS[WHICH];
        let before = total.load(Relaxed);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..EACH {
                        add_at(Of::CardConstants as usize + WHICH, true);
                    }
                    LOCAL.with(|l| {
                        assert_eq!((l.adds.get(), l.counts[Of::CardConstants as usize + WHICH].get()), (77, 77));
                        tell(l);
                        assert_eq!(l.adds.get(), 0);
                    });
                });
            }
        });
        assert_eq!(total.load(Relaxed) - before, 4 * u64::from(EACH));
        add_at(Of::CardConstants as usize + WHICH, false);
        assert_eq!(total.load(Relaxed) - before, 4 * u64::from(EACH) + 1, "at once without the switch");
    }

    /// `cargo test --release -p leonida-gpu --lib counts::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench; run alone"]
    fn bench_a_count_every_thread_adds_to() {
        crate::benchtool::compare(
            "a count every thread adds to",
            100_000,
            |_, i| add_at(i % 3, false),
            |_, i| add_at(i % 3, true),
        );
    }
}
