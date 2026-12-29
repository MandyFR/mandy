//! That a thing is used, told to what loads it: a bit for each of a kind, in one of 503 rows by
//! its number, and one bit for all of them.
//!
//! The title sets the bit each time by a locked step, though it nearly always is set, and so takes
//! the line it lies in from every other thread that is about to do the same. Here it is looked at
//! first, and nothing is written where nothing changes. (Adapted from a GPL-3.0-or-later port.)

use std::sync::atomic::{AtomicU32, Ordering::*};

/// A number that means all of them.
const ALL: u32 = 0x0FFF_FFFF;
/// Where the words of a row are named, and those with the bit of the whole.
const ROW: usize = 0x58;
const ROWS: u32 = 503;
const ROW_SIZE: usize = 0xA0;
const WHOLE: usize = 0x7678;
const WHOLE_WORD: usize = 0x10_4948;
const WHOLE_BIT: u32 = 0x4000;

/// Says that `which` (of its upper four bits nothing) of `table` is used (`title+0x4d9edf0`).
///
/// # Safety
/// As the title calls its own.
pub(crate) unsafe extern "win64" fn used(table: *const u8, which: u32) {
    let which = which & ALL;
    // SAFETY: by contract; the title's own places.
    let (word, bit) = unsafe {
        if which == ALL {
            let words = table.add(WHOLE).cast::<*mut u8>().read();
            (words.add(WHOLE_WORD).cast(), WHOLE_BIT)
        } else {
            let (row, at) = (which % ROWS, which / ROWS);
            let words = table.add(ROW + row as usize * ROW_SIZE);
            let words = words.cast::<*mut u32>().read();
            (words.add(at as usize / 32), 1 << (at % 32))
        }
    };
    // SAFETY: a word of the title's that its threads change by locked steps alone.
    let word = unsafe { AtomicU32::from_ptr(word) };
    if word.load(Relaxed) & bit == 0 {
        word.fetch_or(bit, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Random, ns_of, title};

    type Used = unsafe extern "win64" fn(*const u8, u32);

    fn title_used() -> Option<Used> {
        let base = title()?;
        // SAFETY: the title's function, which has these arguments.
        Some(unsafe { std::mem::transmute::<usize, Used>(base + 0x4D9_EDF0) })
    }

    /// A table whose rows have `WORDS` words each, all in one piece.
    struct Table {
        table: Vec<u64>,
        words: Vec<u32>,
    }

    const WORDS: usize = 64;

    impl Table {
        fn new() -> Self {
            let mut table = vec![0u64; (ROW + ROWS as usize * ROW_SIZE) / 8];
            // (The words of the whole are those of one of the rows, far behind.)
            let last = WORDS * ROWS as usize;
            let mut words = vec![0u32; last + WHOLE_WORD / 4 + 1];
            for row in 0..ROWS as usize {
                table[(ROW + row * ROW_SIZE) / 8] = (&raw mut words[row * WORDS]) as u64;
            }
            table[WHOLE / 8] = (&raw mut words[last]) as u64;
            Self { table, words }
        }
    }

    #[test]
    fn the_titles_bits_are_set() {
        let Some(title_used) = title_used() else {
            return;
        };
        let mut random = Random(20);
        let (mut theirs, mut ours) = (Table::new(), Table::new());
        for round in 0..200_000 {
            let most = ROWS as usize * WORDS * 32;
            let which = match round % 50 {
                0 => ALL,
                1 => most as u32 - 1,
                _ => random.below(most) as u32,
            } | (random.next() as u32) << 28;
            // SAFETY (both): all of it is ours.
            unsafe {
                title_used(theirs.table.as_ptr().cast(), which);
                used(ours.table.as_ptr().cast(), which);
            }
            if round % 1000 == 0 {
                assert!(theirs.words == ours.words, "{which:#x}");
            }
            if round % 5000 == 0 {
                theirs.words.fill(0);
                ours.words.fill(0);
            }
        }
        assert!(theirs.words == ours.words);
    }

    /// The numbers the title divides by, by multiplying: no other number comes out than by ours.
    #[test]
    fn every_number_has_the_titles_place() {
        for which in (0..ALL).step_by(7).chain(ALL - 2000..ALL) {
            let by = u64::from(which) * 0x1049_49CD;
            assert_eq!((by >> 0x25) as u32, which / ROWS);
            assert_eq!((by >> 0x2A) as u32, which / ROWS / 32);
        }
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_marks() {
        let Some(title_used) = title_used() else {
            return;
        };
        let mut random = Random(21);
        let table = Table::new();
        let table = table.table.as_ptr() as usize;
        let which: Vec<_> = (0..512).map(|_| random.below(200_000) as u32).collect();
        let run = |f: Used| {
            // SAFETY: all of it is ours.
            which.iter().for_each(|&n| unsafe { f(table as _, n) });
        };
        ns_of("a mark", which.len(), || run(title_used), || run(used));
        // And while others do the same, as the title's threads do.
        for others in [3, 7] {
            for (name, f) in [("the title's", title_used), ("ours", used as Used)] {
                let stop = std::sync::atomic::AtomicBool::new(false);
                std::thread::scope(|scope| {
                    for _ in 0..others {
                        scope.spawn(|| {
                            while !stop.load(Relaxed) {
                                run(f);
                            }
                        });
                    }
                    let from = std::time::Instant::now();
                    (0..4000).for_each(|_| run(f));
                    let ns = from.elapsed().as_secs_f64() * 1e9 / (4000 * which.len()) as f64;
                    stop.store(true, Relaxed);
                    println!("a mark beside {others} threads: {ns:.1} ns {name}");
                });
            }
        }
    }
}
