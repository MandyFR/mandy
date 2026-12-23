//! The constants a thread keeps for its shaders, across a cut.
//!
//! The title has eight blocks of them for each recording thread, in its own image
//! ([`BLOCKS`]). A pass sets the values it knows of, each if it is not what is there
//! already, and says that the block changed; the next draw sends the blocks that
//! changed, whole. So a draw's constants are what its pass set and, for every value it
//! did not set, what an earlier pass left there on this thread.
//!
//! A later piece begins on another thread, whose blocks are as some other phase left
//! them. Waiting for the piece before it to leave its own would have each piece begin
//! when the one before it ends. But what a phase leaves at a cut is the same in every
//! frame, or nearly: so a piece is given what was there the last time ([`given`]), and
//! has all of it sent anew at its first draw. What is not as the last time is counted by
//! where it is and said in the log ([`says`]): only such a value, and only where no
//! pass of the piece sets it ahead of a draw that reads it, is of the frame before.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use super::found::Element;
use super::names::NAMES_CHANGED_AT;
use super::steps::PIECES;

/// The blocks: where the title's build has them, a thread's bytes of each, and the bit
/// that says it changed, all as `title+0x4e308e0` sends them.
pub(super) const BLOCKS: [(usize, usize, u32); 8] = [
    (0x8FC_A220, 0x80, 0x1),
    (0x8FC_A520, 0x44, 0x2),
    (0x8FC_A6C0, 0x154, 0x4),
    (0x8FC_AEC0, 0x7FC, 0x8),
    (0x8FC_DEB0, 0x290, 0x20),
    (0x8FC_EE10, 0xC, 0x100),
    (0x8FC_EE60, 0x120, 0x800),
    (0x8FC_F520, 0x44, 0x1000),
];
/// A thread's word of what changed.
pub(super) const CHANGED: usize = 0x8FC_F880;
/// What in a context says that one did (beside the names' own bits).
const ONE_CHANGED: u64 = 1 << 40;

const WORDS: usize = {
    let (mut words, mut i) = (0, 0);
    while i < BLOCKS.len() {
        words += BLOCKS[i].1 / 4;
        i += 1;
    }
    words
};

/// What the thread that came by a cut last had there.
struct Kept {
    there: AtomicBool,
    words: [AtomicU32; WORDS],
    /// Since the last line: how often one came by, and how often each word was not what
    /// it had been the time before.
    times: AtomicU32,
    moved: [AtomicU32; WORDS],
}

impl Kept {
    const fn new() -> Self {
        Self {
            there: AtomicBool::new(false),
            words: [const { AtomicU32::new(0) }; WORDS],
            times: AtomicU32::new(0),
            moved: [const { AtomicU32::new(0) }; WORDS],
        }
    }
}

/// By phase, then by cut.
static KEPT: [[Kept; PIECES]; 2] = [const { [const { Kept::new() }; PIECES] }; 2];

/// This thread's words of the blocks in their order, and its word of what changed;
/// `None` where the title's arrays are not known.
fn own(elements: &[Element]) -> Option<(Vec<*mut u32>, *mut u32)> {
    let find = |array: usize, len: usize| elements.iter().find(|e| e.array == array && e.len >= len).map(|e| e.at);
    let mut words = Vec::with_capacity(WORDS);
    for (array, len, _) in BLOCKS {
        let at = find(array, len)?;
        words.extend((0..len / 4).map(|i| (at + i * 4) as *mut u32));
    }
    Some((words, find(CHANGED, 4)? as *mut u32))
}

/// This thread is at `cut` of `phase` with these elements of the title's arrays.
///
/// # Safety
/// They are this thread's own.
pub(super) unsafe fn leaves(phase: u8, cut: usize, elements: &[Element]) {
    let Some((words, _)) = own(elements) else { return };
    let kept = &KEPT[usize::from(phase)][cut];
    let known = kept.there.load(Relaxed);
    for (word, (was, moved)) in words.iter().zip(kept.words.iter().zip(&kept.moved)) {
        // SAFETY: by contract.
        let now = unsafe { word.read() };
        if was.swap(now, Relaxed) != now && known {
            moved.fetch_add(1, Relaxed);
        }
    }
    kept.times.fetch_add(u32::from(known), Relaxed);
    kept.there.store(true, Relaxed);
}

/// This thread's piece begins at `cut` of `phase`: its blocks are what was there the
/// last time, and its first draw sends them. Whether there was a last time.
///
/// # Safety
/// The elements are this thread's own and `context` its live context.
pub(super) unsafe fn given(phase: u8, cut: usize, context: usize, elements: &[Element]) -> bool {
    let kept = &KEPT[usize::from(phase)][cut];
    let Some((words, changed)) = own(elements).filter(|_| kept.there.load(Relaxed)) else { return false };
    // SAFETY: by contract.
    unsafe {
        for (word, was) in words.iter().zip(&kept.words) {
            word.write(was.load(Relaxed));
        }
        changed.write(BLOCKS.iter().fold(changed.read(), |bits, block| bits | block.2));
        let names = (context + NAMES_CHANGED_AT) as *mut u64;
        names.write(names.read() | ONE_CHANGED);
    }
    true
}

/// Where word `i` is, for the log: its block's place, and the byte in it.
fn place(mut i: usize) -> (usize, usize) {
    for (array, len, _) in BLOCKS {
        if i < len / 4 {
            return (array, i * 4);
        }
        i -= len / 4;
    }
    (0, i)
}

/// For the log: by cut, how many of the words were not as the last time, and the five
/// that most often were not.
pub(super) fn says(phase: u8) -> String {
    let mut out = Vec::new();
    for (cut, kept) in KEPT[usize::from(phase)].iter().enumerate() {
        let times = kept.times.swap(0, Relaxed);
        let mut moved: Vec<(u32, usize)> = kept.moved.iter().map(|n| n.swap(0, Relaxed)).zip(0..).filter(|&(n, _)| n != 0).collect();
        if times == 0 || moved.is_empty() {
            continue;
        }
        moved.sort_unstable_by_key(|&(n, i)| (std::cmp::Reverse(n), i));
        let worst: Vec<String> = moved
            .iter()
            .take(5)
            .map(|&(n, i)| {
                let (array, at) = place(i);
                format!("{array:x}+{at:#x} {n}")
            })
            .collect();
        out.push(format!("cut {cut}: {} of {WORDS} words, in {times} times {}", moved.len(), worst.join(", ")));
    }
    if out.is_empty() { "all".to_string() } else { format!("all but, at {}", out.join("; ")) }
}

/// As at the start of the process.
#[cfg(test)]
pub(super) fn forget(phase: u8) {
    for kept in &KEPT[usize::from(phase)] {
        kept.there.store(false, Relaxed);
        kept.times.store(0, Relaxed);
        kept.moved.iter().for_each(|n| n.store(0, Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blocks_are_the_titles_arrays_with_one_for_each_thread() {
        use leonida_game::subrender::By;
        let known = leonida_game::hooks::hooks(crate::join_wake::BUILD).and_then(|h| h.subrender).unwrap();
        for (array, len) in BLOCKS.iter().map(|b| (b.0, b.1)).chain([(CHANGED, 4)]) {
            let table = known.tables.iter().find(|t| t.rva == array).unwrap_or_else(|| panic!("title+{array:#x}"));
            assert_eq!((table.stride, table.rows[0], table.by), (len, 0, By::Slot), "title+{array:#x}");
        }
        assert!(BLOCKS.iter().all(|b| b.1.is_multiple_of(4) && b.2.is_power_of_two()));
        assert_eq!([place(0), place(0x20), place(WORDS - 1)], [(0x8FC_A220, 0), (0x8FC_A520, 0), (0x8FC_F520, 0x40)]);
    }
}
