//! What the engine's contexts put into their pages of the frames' memory (`docs/PC_RENDER.md`, "Without Resizable BAR").
//!
//! The engine only writes there, so nothing of it says when it is done with something. But whoever records has a page of his own and takes room
//! from its end downwards, and the card reads none of it before the segment is submitted. So what lies between where he was at the last segment's
//! end and where he is now goes to the card with the segment's lists. A page he left on the way counts until then too: he may take the next one before he
//! has written what he took from the last.
//!
//! One thing is written behind the end of the segment it was taken in. A pass that draws meshlets takes three tables for them, and when its context has had
//! many pages the engine closes the list in the middle of the pass (+0x93250) and goes on filling the same tables behind it (+0x399a10). The card read what an
//! earlier frame had left there. So the tables a thread's pass has go along again, whole, at every end while it has them, and once more at the end
//! behind that ([`again`]): 88 KiB at the most, and only in the middle of a pass. `LEONIDA_NATIVE_RENDER_TABLES_AGAIN=0`: not.

use std::cell::Cell;
use std::sync::OnceLock;

use crate::title::get;

/// Where the engine's block for a list has the place in the page, down to which it is taken.
pub(super) const PLACE: usize = 0x90;

/// The tables of a pass that draws meshlets: where the engine's variables of the thread have the address of each (0: none), and its bytes. (+0x5574d60 takes
/// them; +0x5233050 gives them back as the pass ends, before its last list is closed.)
const TABLES: [(usize, usize); 3] = [(0x8f0, 0x6000), (0x8f8, 0x4000), (0x900, 0xc000)];

/// A segment ends: `now` is where the pass on this thread has its tables, `before` where it had them as the last segment ended (0: none).
/// Each stretch (its address, its bytes) that goes to the card once more: what the pass has, and what it had, for it wrote there since.
pub(super) fn again(before: [usize; TABLES.len()], now: [usize; TABLES.len()]) -> impl Iterator<Item = (usize, usize)> {
    std::iter::zip(TABLES, std::iter::zip(before, now)).flat_map(|((_, bytes), (before, now))| {
        let had = if before == now { 0 } else { before };
        [now, had].into_iter().filter(|&at| at != 0).map(move |at| (at, bytes))
    })
}

/// Where the pass on this thread has its tables, by the block of the engine's variables of the thread (0: there is none, and no table then).
///
/// # Safety
/// `block` is 0 or that block, on its thread.
unsafe fn tables(block: usize) -> [usize; TABLES.len()] {
    // SAFETY: the caller's. (What stands there is only compared with the pages: nobody reads through it.)
    TABLES.map(|(at, _)| if block == 0 { 0 } else { unsafe { get::<usize>(block + at) } })
}

/// The block of the engine's variables of this thread, 0 where there is none.
pub(super) fn block_of_this_thread() -> usize {
    let Some(index) = leonida_native_loader::title_tls_index() else { return 0 };
    let all: usize;
    // SAFETY: the thread's own table of such blocks, which has a place for every number Windows gave out.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) all, options(nostack, readonly, preserves_flags));
        if all == 0 { 0 } else { get::<usize>(all + 8 * index as usize) }
    }
}

/// A segment ends on this thread: whether its pass has tables still, and what goes along again ([`again`]).
///
/// # Safety
/// `block` is what [`block_of_this_thread`] says.
pub(super) unsafe fn tables_again(block: usize) -> (bool, impl Iterator<Item = (usize, usize)>) {
    thread_local! {
        /// Where they were at the last end. (Of the thread, not of a context: they are.)
        static BEFORE: Cell<[usize; TABLES.len()]> = const { Cell::new([0; TABLES.len()]) };
    }
    static ON: OnceLock<bool> = OnceLock::new();
    // SAFETY: the caller's.
    let now = if *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_RENDER_TABLES_AGAIN")) { unsafe { tables(block) } } else { [0; TABLES.len()] };
    (now != [0; TABLES.len()], again(BEFORE.replace(now), now))
}

#[derive(Default)]
pub(super) struct Filled {
    /// Where the page begins; and everything from `to` to its end is with the card, or in `before`. (Both 0: there is no page yet.)
    from: usize,
    to: usize,
    before: Vec<(usize, usize)>,
}

impl Filled {
    /// He was at `place` in his page and has another, with room for `bytes` from `from` on.
    pub(super) fn page(&mut self, place: usize, from: usize, bytes: usize) {
        self.until(place);
        (self.from, self.to) = (from, from + bytes);
    }

    /// The segment ends, with him at `place`: every stretch (its address, its bytes) that was filled since the last one did.
    pub(super) fn ends(&mut self, place: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.until(place);
        self.before.drain(..)
    }

    fn until(&mut self, place: usize) {
        // (Anything else is no place in this page.)
        if (self.from..self.to).contains(&place) {
            self.before.push((place, self.to - place));
            self.to = place;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_taken_since_the_last_segment_comes_once_with_the_pages_left_on_the_way() {
        let mut f = Filled::default();
        let ends = |f: &mut Filled, place| f.ends(place).collect::<Vec<_>>();
        // No page yet, whatever stands in the block.
        assert_eq!(ends(&mut f, 0x5000), []);
        f.page(0, 0x1_0000, 0x1_0000);
        assert_eq!(ends(&mut f, 0x1_f000), [(0x1_f000, 0x1000)]);
        assert_eq!(ends(&mut f, 0x1_f000), []);
        // Two more pages in one segment; the second one is full to its beginning.
        f.page(0x1_0100, 0x6_0000, 0x2_0000);
        f.page(0x6_0000, 0x8_0000, 0x2_0000);
        assert_eq!(ends(&mut f, 0x9_ff00), [(0x1_0100, 0xef00), (0x6_0000, 0x2_0000), (0x9_ff00, 0x100)]);
        // What is no place in the page changes nothing.
        assert_eq!(ends(&mut f, 0x7_fff0), []);
        assert_eq!(ends(&mut f, 0xf0_0000), []);
        assert_eq!(ends(&mut f, 0x9_fe00), [(0x9_fe00, 0x100)]);
    }

    #[test]
    fn where_the_tables_are_stands_among_the_threads_variables() {
        let mut block = [0u64; 0x120 + 1];
        (block[0x11e], block[0x11f], block[0x120]) = (0x1_0000, 0x2_0000, 0x3_0000);
        // SAFETY: the test's words, where the engine's would be.
        assert_eq!(unsafe { (tables(block.as_ptr() as usize), tables(0)) }, ([0x1_0000, 0x2_0000, 0x3_0000], [0; 3]));
        // A thread without the title has none.
        assert_eq!(block_of_this_thread(), 0);
    }

    #[test]
    fn a_thread_remembers_what_its_pass_had_as_the_last_segment_ended() {
        let mut block = [0u64; 0x120 + 1];
        let mut ends = |tables: [u64; 3]| {
            block[0x11e..].copy_from_slice(&tables);
            // SAFETY: the test's words, where the engine's would be.
            let (still, again) = unsafe { tables_again(block.as_ptr() as usize) };
            (still, again.collect::<Vec<_>>())
        };
        let (none, has) = ([0; 3], [0x1_0000, 0x2_0000, 0x3_0000]);
        let whole = vec![(0x1_0000, 0x6000), (0x2_0000, 0x4000), (0x3_0000, 0xc000)];
        assert_eq!(ends(none), (false, vec![]));
        // Two lists closed in the middle of the pass, and the one behind it.
        assert_eq!([ends(has), ends(has), ends(none)], [(true, whole.clone()), (true, whole.clone()), (false, whole)]);
        assert_eq!(ends(none), (false, vec![]));
    }

    /// By its text: the hooks' own test has no thread of the engine's, so nothing else would say it.
    #[test]
    fn the_end_of_a_segment_hands_the_tables_on_and_counts_them() {
        let text = include_str!("hooks.rs").replace("\r\n", "\n");
        let hook = text.split_once("listening(\"a segment's end\"").and_then(|(_, rest)| rest.split_once("\n}\n")).expect("the hook").0;
        for line in [
            "let (still, tables) = unsafe { filled::tables_again(filled::block_of_this_thread()) };",
            ".ends(place).chain(tables).for_each(|(at, bytes)| s.r.space.page_filled(at, bytes));",
            "s.stock.tables(still);",
        ] {
            assert_eq!(hook.matches(line).count(), 1, "{line}");
        }
    }

    #[test]
    fn a_table_that_stays_goes_again_at_every_end_and_once_more_when_it_is_given_back() {
        let all = |before, now| again(before, now).collect::<Vec<_>>();
        // No pass has any.
        assert_eq!(all([0; 3], [0; 3]), []);
        let had = [0x1_0000, 0x2_0000, 0x3_0000];
        let whole = [(0x1_0000, 0x6000), (0x2_0000, 0x4000), (0x3_0000, 0xc000)];
        // The first end with them, and any other while they stay: each once.
        assert_eq!(all([0; 3], had), whole);
        assert_eq!(all(had, had), whole);
        // The pass is over and gave them back: what it wrote since the last end is there all the same.
        assert_eq!(all(had, [0; 3]), whole);
        // One was changed for another: both.
        assert_eq!(all(had, [0x1_0000, 0x5_0000, 0x3_0000]), [(0x1_0000, 0x6000), (0x5_0000, 0x4000), (0x2_0000, 0x4000), (0x3_0000, 0xc000)]);
    }
}
