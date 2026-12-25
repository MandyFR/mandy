//! The room the title has for its materials' constants (`leonida_game::hooks::ConstantRoom`): how full it gets.
//!
//! Each material of what is loaded keeps its numbers and its list of textures in blocks of one heap of the graphics
//! memory, 18 MiB as the title makes it. A view from far away through a narrow lens (a rifle's scope, binoculars, the
//! phone's zoom) loads the finest models of a whole district, and a texture that changes its levels has its material's
//! list cut anew, the old one kept for some frames. The title's allocator has no answer for a full heap: it hands out
//! the 16 bytes before it, which each caller writes past, or reads on far outside its bitmap. And the fuller the heap,
//! the longer each search through the bitmap: the picture stands still before the title stops.
//!
//! **The count.** Four times a second a thread of the lowest priority copies the title's bitmap (144 KiB) and counts the
//! free units and the longest run of them; no thread of the title's waits for it or runs a line more. Once a minute,
//! one INFO line: what is taken now, the most of the minute and of the run, the longest run that is free, the blocks
//! that wait to be given back. A short stand between two looks is not seen.
//!
//! `LEONIDA_CONSTANT_ROOM_LOG=0` leaves the count out.

use std::time::{Duration, Instant};

use leonida_game::hooks::ConstantRoom;

const EVERY: Duration = Duration::from_millis(250);
const LINE_EVERY: Duration = Duration::from_secs(60);
/// More words than a bitmap of the title's has: a count past it is no longer the title's (its end tears the heap down).
const MOST_WORDS: u32 = 1 << 20;

/// What one look at the bitmap finds, in units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    units: usize,
    free: usize,
    longest: usize,
    /// Blocks on the lists of those to give back later.
    waiting: usize,
}

impl Look {
    fn taken(&self) -> usize {
        (self.units - self.free) * ConstantRoom::UNIT
    }
}

/// The free units of a bitmap (a set bit for each) and the longest run of them, of its first `units`.
fn tally(words: &[u32], units: usize) -> (usize, usize) {
    let (mut free, mut longest, mut run) = (0, 0, 0);
    for (at, &word) in words.iter().enumerate() {
        let within = units.saturating_sub(at * 32).min(32);
        let word = if within == 32 { word } else { word & ((1u32 << within) - 1) };
        free += word.count_ones() as usize;
        if word == u32::MAX {
            run += 32;
            continue;
        }
        let mut left = word;
        run += left.trailing_ones() as usize;
        longest = longest.max(run);
        run = left.leading_ones() as usize;
        // The runs inside the word.
        while left != 0 {
            left >>= left.trailing_zeros();
            let ones = left.trailing_ones();
            longest = longest.max(ones as usize);
            left = left.checked_shr(ones).unwrap_or(0);
        }
    }
    (free, longest.max(run))
}

/// The heap as it is now; `None` before the title made it, or when what is read is not one.
fn look(table: &ConstantRoom, base: usize, words: &mut Vec<u32>) -> Option<Look> {
    use crate::player::mem::read;
    let word = |at: usize| {
        let mut b = [0u8; 4];
        read(base + at, &mut b).then(|| u32::from_le_bytes(b))
    };
    let mut made = [0u8];
    if !read(base + table.made, &mut made) || made[0] == 0 {
        return None;
    }
    let mut bitmap = [0u8; 8];
    let (count, units) = (word(table.words)?, word(table.units)?);
    if !read(base + table.bitmap, &mut bitmap) || count == 0 || count > MOST_WORDS || units.div_ceil(32) > count {
        return None;
    }
    words.resize(count as usize, 0);
    // SAFETY: the vector's own words, as bytes.
    let bytes = unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), words.len() * 4) };
    if !read(usize::from_le_bytes(bitmap), bytes) {
        return None;
    }
    let (free, longest) = tally(words, units as usize);
    let waiting = table.waiting.iter().filter_map(|&at| word(at)).map(|n| n as usize).sum();
    Some(Look { units: units as usize, free, longest, waiting })
}

/// The run so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Most {
    /// Of the minute and of the run, in bytes.
    minute: usize,
    run: usize,
    waiting: usize,
}

impl Most {
    fn see(&mut self, look: &Look) {
        self.minute = self.minute.max(look.taken());
        self.run = self.run.max(look.taken());
        self.waiting = self.waiting.max(look.waiting);
    }

    fn text(&self, look: &Look) -> String {
        let room = look.units * ConstantRoom::UNIT;
        let of = |bytes: usize| format!("{:.1} MiB ({} %)", mib(bytes), bytes * 100 / room.max(1));
        format!(
            "constants room: {} of {:.1} MiB taken by the materials now; at most {} in the last minute, {} in the run; the \
             longest free run {} KiB; {} blocks wait to be given back, {} at most (LEONIDA_CONSTANT_ROOM_LOG)",
            of(look.taken()),
            mib(room),
            of(self.minute),
            of(self.run),
            look.longest * ConstantRoom::UNIT >> 10,
            look.waiting,
            self.waiting,
        )
    }

    fn next_minute(&mut self) {
        (self.minute, self.waiting) = (0, 0);
    }
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

/// Whether the heap can no longer give the title's largest block, of 64 KiB.
fn full(look: &Look) -> bool {
    look.longest * ConstantRoom::UNIT < 64 << 10
}

fn watch(table: ConstantRoom, base: usize) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
    // SAFETY: this thread's own priority.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    let (mut words, mut most, mut said, mut line) = (Vec::new(), Most::default(), false, Instant::now());
    loop {
        std::thread::sleep(EVERY);
        let Some(now) = look(&table, base, &mut words) else { continue };
        most.see(&now);
        if full(&now) && !said {
            said = true;
            tracing::warn!("{}: full, the title writes outside it from here on", most.text(&now));
        }
        if line.elapsed() >= LINE_EVERY {
            tracing::info!("{}", most.text(&now));
            most.next_minute();
            line = Instant::now();
        }
    }
}

/// Starts the count if there is a table for the build and the title's allocator is the one it names. Call before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.constant_room) else { return };
    // SAFETY: mapped code of the image the table is for; no title code runs yet.
    let known = [table.allocator, table.free].iter().all(|(at, code)| unsafe { code.read(base + at) }.is_some());
    if !known {
        tracing::warn!("constants room: the title's code is not the one the table names; left alone");
        return;
    }
    if leonida_core::switch::on_by_default("LEONIDA_CONSTANT_ROOM_LOG") {
        let made = std::thread::Builder::new().name("constants room".into()).spawn(move || watch(table, base));
        if let Err(e) = made {
            tracing::warn!("constants room: not counted ({e})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bitmap of `units` with the runs `free` (first unit, how many) free, as the title keeps it.
    fn bitmap(units: usize, free: &[(usize, usize)]) -> Vec<u32> {
        let mut words = vec![0u32; units.div_ceil(32)];
        for &(first, many) in free {
            for unit in first..first + many {
                words[unit / 32] |= 1 << (unit % 32);
            }
        }
        words
    }

    #[test]
    fn free_units_and_their_longest_run_are_counted_across_words() {
        assert_eq!(tally(&bitmap(128, &[]), 128), (0, 0));
        assert_eq!(tally(&bitmap(128, &[(0, 128)]), 128), (128, 128));
        assert_eq!(tally(&bitmap(128, &[(30, 40), (100, 3)]), 128), (43, 40));
        assert_eq!(tally(&bitmap(128, &[(3, 5), (10, 9), (31, 1)]), 128), (15, 9));
        assert_eq!(tally(&bitmap(128, &[(31, 1), (32, 1)]), 128), (2, 2));
        assert_eq!(tally(&bitmap(96, &[(64, 32)]), 96), (32, 32));
        // Bits past the last unit are no units.
        assert_eq!(tally(&[u32::MAX, u32::MAX], 40), (40, 40));
    }

    #[test]
    fn the_tally_is_that_of_a_plain_walk() {
        let mut seed = 0x9E37_79B9u32;
        for round in 0..200 {
            let words: Vec<u32> = (0..64)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    match (seed >> 8) % 4 {
                        0 => u32::MAX,
                        1 => 0,
                        _ => seed,
                    }
                })
                .collect();
            let units = 64 * 32 - round;
            let (mut free, mut longest, mut run) = (0, 0, 0);
            for unit in 0..units {
                run = if words[unit / 32] >> (unit % 32) & 1 != 0 { run + 1 } else { 0 };
                free += usize::from(run > 0);
                longest = longest.max(run);
            }
            assert_eq!(tally(&words, units), (free, longest), "{units}");
        }
    }

    #[test]
    fn the_line_says_the_most_of_the_minute_and_of_the_run() {
        let look = |taken: usize, waiting| Look { units: 1 << 20, free: (1 << 20) - (taken << 16), longest: 8192, waiting };
        let mut most = Most::default();
        for (taken, waiting) in [(9, 40), (14, 900), (8, 10)] {
            most.see(&look(taken, waiting));
        }
        assert_eq!(
            most.text(&look(8, 10)),
            "constants room: 8.0 MiB (50 %) of 16.0 MiB taken by the materials now; at most 14.0 MiB (87 %) in the last \
             minute, 14.0 MiB (87 %) in the run; the longest free run 128 KiB; 10 blocks wait to be given back, 900 at \
             most (LEONIDA_CONSTANT_ROOM_LOG)"
        );
        most.next_minute();
        most.see(&look(3, 1));
        assert_eq!(most, Most { minute: 3 << 20, run: 14 << 20, waiting: 1 });
    }

    #[test]
    fn a_heap_is_full_once_it_has_no_run_for_the_largest_block() {
        assert!(full(&Look { units: 1 << 20, free: 9000, longest: 4095, waiting: 0 }));
        assert!(!full(&Look { units: 1 << 20, free: 9000, longest: 4096, waiting: 0 }));
    }
}
