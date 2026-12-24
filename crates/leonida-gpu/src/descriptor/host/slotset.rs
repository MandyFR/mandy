//! Which title slots of a view heap hold buffer views, and which of them were
//! written since the pass over them last asked ([`super::HostHeap`]
//! `note_buffer`, `buffer_changes`): a bit a slot, with no lock.
//!
//! The title's threads write some thousand buffer views a frame while it
//! streams, and each write noted its slot in a hashed set behind one lock of
//! the heap's, which the threads of the pass took too; a slot that went from
//! a texture to a buffer or back also moved in a sorted set of some 80,000
//! behind another. `LEONIDA_SLOT_BITS=0` keeps those sets.
//!
//! Source: docs/credits.md.

use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

/// A set of slots many threads add to and one takes whole: a bit a slot, and
/// a bit for each word of those, so that taking it reads what holds something.
pub(super) struct Bits {
    words: Box<[AtomicU64]>,
    /// Bit `w % 64` of word `w / 64`: `words[w]` may hold something.
    summary: Box<[AtomicU64]>,
}

fn zeros(n: usize) -> Box<[AtomicU64]> {
    (0..n).map(|_| AtomicU64::new(0)).collect()
}

impl Bits {
    fn new(slots: u32) -> Self {
        let words = (slots as usize).div_ceil(64);
        Bits {
            words: zeros(words),
            summary: zeros(words.div_ceil(64)),
        }
    }

    /// Adds `slot`. What the thread wrote before is seen by the thread that
    /// takes the slot: the slot's word is written every time, set already or
    /// not, so this comes before the taking (which then gives the slot) or
    /// after it (and the slot is there for the next).
    ///
    /// The summary is read after the slot's word is written, and
    /// [`Bits::take`] empties the summary before it reads the words. So if
    /// the summary's bit is set here, whoever empties it next reads the word
    /// after this write; and if it is not, it is set.
    #[inline]
    fn insert(&self, slot: u32) {
        let word = slot as usize / 64;
        let Some(bits) = self.words.get(word) else {
            return;
        };
        bits.fetch_or(1 << (slot % 64), SeqCst);
        let (above, bit) = (&self.summary[word / 64], 1 << (word % 64));
        if above.load(SeqCst) & bit == 0 {
            above.fetch_or(bit, SeqCst);
        }
    }

    fn contains(&self, slot: u32) -> bool {
        self.words
            .get(slot as usize / 64)
            .is_some_and(|bits| bits.load(SeqCst) >> (slot % 64) & 1 == 1)
    }

    /// Takes every slot out, in order.
    fn take(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for (i, above) in self.summary.iter().enumerate() {
            if above.load(SeqCst) == 0 {
                continue;
            }
            each_bit(above.swap(0, SeqCst), |b| {
                let word = i * 64 + b;
                each_bit(self.words[word].swap(0, SeqCst), |s| {
                    out.push((word * 64 + s) as u32);
                });
            });
        }
        out
    }
}

/// `f` of each bit of `word` that is set, from the lowest.
fn each_bit(mut word: u64, mut f: impl FnMut(usize)) {
    while word != 0 {
        f(word.trailing_zeros() as usize);
        word &= word - 1;
    }
}

/// The slots written since they were last taken.
pub(super) enum Written {
    Bits(Bits),
    Listed(Mutex<HashSet<u32>>),
}

impl Written {
    pub(super) fn new(slots: u32, bits: bool) -> Self {
        if bits {
            Written::Bits(Bits::new(slots))
        } else {
            Written::Listed(Mutex::default())
        }
    }

    #[inline]
    pub(super) fn insert(&self, slot: u32) {
        match self {
            Written::Bits(bits) => bits.insert(slot),
            Written::Listed(set) => {
                set.lock().unwrap_or_else(|e| e.into_inner()).insert(slot);
            }
        }
    }

    pub(super) fn contains(&self, slot: u32) -> bool {
        match self {
            Written::Bits(bits) => bits.contains(slot),
            Written::Listed(set) => set
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&slot),
        }
    }

    /// Takes them all out.
    pub(super) fn take(&self) -> Vec<u32> {
        match self {
            Written::Bits(bits) => bits.take(),
            Written::Listed(set) => {
                std::mem::take(&mut *set.lock().unwrap_or_else(|e| e.into_inner()))
                    .into_iter()
                    .collect()
            }
        }
    }
}

/// The slots that hold a buffer view: the bit of each, which a slot's makings
/// change under the slot's own lock, and with `LEONIDA_SLOT_BITS=0` the
/// sorted set beside them that every change went into.
pub(super) struct Holding {
    bits: Box<[AtomicU64]>,
    listed: Option<Mutex<BTreeSet<u32>>>,
}

impl Holding {
    pub(super) fn new(slots: u32, bits: bool) -> Self {
        Holding {
            bits: zeros((slots as usize).div_ceil(64)),
            listed: (!bits).then(Mutex::default),
        }
    }

    #[inline]
    pub(super) fn contains(&self, slot: u32) -> bool {
        self.bits
            .get(slot as usize / 64)
            .is_some_and(|word| word.load(SeqCst) >> (slot % 64) & 1 == 1)
    }

    /// `slot` holds a buffer view (`holds`) or none from now on; whether it
    /// did. Called under the slot's own lock.
    pub(super) fn set(&self, slot: u32, holds: bool) -> bool {
        let Some(word) = self.bits.get(slot as usize / 64) else {
            return false;
        };
        if let Some(listed) = &self.listed {
            let mut listed = listed.lock().unwrap_or_else(|e| e.into_inner());
            if holds {
                listed.insert(slot);
            } else {
                listed.remove(&slot);
            }
        }
        let bit = 1 << (slot % 64);
        let was = if holds {
            word.fetch_or(bit, SeqCst)
        } else {
            word.fetch_and(!bit, SeqCst)
        };
        was & bit != 0
    }

    /// Up to `most` of them from slot `from` up, in order.
    pub(super) fn from(&self, from: u32, most: usize) -> Vec<u32> {
        if let Some(listed) = &self.listed {
            let listed = listed.lock().unwrap_or_else(|e| e.into_inner());
            return listed.range(from..).take(most).copied().collect();
        }
        let mut out = Vec::new();
        for (i, word) in self.bits.iter().enumerate().skip(from as usize / 64) {
            if out.len() >= most {
                break;
            }
            each_bit(word.load(SeqCst), |b| {
                let slot = (i * 64 + b) as u32;
                if slot >= from {
                    out.push(slot);
                }
            });
        }
        out.truncate(most);
        out
    }

    /// How many they are.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(super) fn len(&self) -> usize {
        self.bits
            .iter()
            .map(|word| word.load(SeqCst).count_ones() as usize)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u64);

    impl Random {
        fn below(&mut self, most: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as u32 % most
        }
    }

    /// The same turns on the bits and on the sets they replace: the same
    /// answers, but for the order a hashed set gives.
    #[test]
    fn the_bits_answer_as_the_sets_did() {
        for slots in [1u32, 63, 64, 65, 4096, 100_003] {
            let mut random = Random(0x1234_5678_9abc + u64::from(slots));
            let (new, old) = (Written::new(slots, true), Written::new(slots, false));
            let (holds, held) = (Holding::new(slots, true), Holding::new(slots, false));
            let (mut taken, mut left) = (0, 0);
            for turn in 0..20_000 {
                let slot = random.below(slots);
                match random.below(100) {
                    0..60 => {
                        new.insert(slot);
                        old.insert(slot);
                    }
                    60..75 => {
                        let now = random.below(3) != 0;
                        let was = holds.set(slot, now);
                        assert_eq!(was, held.set(slot, now));
                        left += usize::from(was && !now);
                        assert_eq!(holds.contains(slot), now);
                    }
                    75..98 => assert_eq!(new.contains(slot), old.contains(slot)),
                    98 => {
                        let (bits, mut set) = (new.take(), old.take());
                        set.sort_unstable();
                        assert_eq!(bits, set, "{slots} slots, turn {turn}");
                        taken += bits.len();
                    }
                    _ => {
                        let most = [0, 1, 7, usize::MAX][random.below(4) as usize];
                        assert_eq!(holds.from(slot, most), held.from(slot, most));
                        assert_eq!(holds.len(), held.from(0, usize::MAX).len());
                    }
                }
            }
            assert!(taken > 0 && left > 0);
        }
    }

    #[test]
    fn a_slot_past_the_end_is_in_no_set() {
        let (written, holding) = (Written::new(64, true), Holding::new(64, true));
        written.insert(64);
        assert!(!written.contains(64) && written.take().is_empty());
        assert!(!holding.set(64, true) && !holding.contains(64));
        assert!(holding.from(64, usize::MAX).is_empty());
    }

    /// A slot noted already is written and noted again at the moment it is
    /// taken: the taking reads the new record, or the slot is there for the
    /// next one. (A note that left the word as it is, the slot being in it,
    /// could be overtaken by its own record's write.)
    #[test]
    fn a_slot_noted_again_as_it_is_taken_is_not_lost() {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        const ROUNDS: u32 = 100_000;
        let written = Written::new(64, true);
        let record = AtomicU32::new(0);
        let turn = [AtomicU32::new(0), AtomicU32::new(0)];
        // Both threads begin a round's step together.
        let meet = |me: usize, step: u32| {
            turn[me].store(step, SeqCst);
            let mut spins = 0;
            while turn[1 - me].load(SeqCst) < step {
                std::hint::spin_loop();
                spins += 1;
                if spins % 4096 == 0 {
                    std::thread::yield_now();
                }
            }
        };
        std::thread::scope(|s| {
            s.spawn(|| {
                for round in 1..=ROUNDS {
                    meet(0, round * 2 - 1);
                    record.store(round, Relaxed);
                    written.insert(5);
                    meet(0, round * 2);
                }
            });
            let (mut seen, mut lost) = (0, 0);
            for round in 1..=ROUNDS {
                written.insert(5);
                meet(1, round * 2 - 1);
                if !written.take().is_empty() {
                    seen = record.load(Relaxed);
                }
                meet(1, round * 2);
                // (The other thread waits for the next round.)
                lost += u32::from(seen != round && !written.contains(5));
            }
            assert_eq!(lost, 0, "records written, not read and not noted, of {ROUNDS}");
        });
    }

    /// Threads write slots' records and note them, while one takes what is
    /// noted and reads the records: once all are done, the last record of
    /// every slot was read, whether its note found the slot noted already or
    /// not.
    #[test]
    fn no_write_noted_is_missed_by_the_thread_that_takes_them() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        const SLOTS: u32 = 256;
        const WRITERS: u32 = 4;
        for round in 0..40u32 {
            let written = Written::new(SLOTS, true);
            let records: Vec<AtomicU64> = (0..SLOTS).map(|_| AtomicU64::new(0)).collect();
            let done = AtomicBool::new(false);
            let seen = std::thread::scope(|s| {
                let writers: Vec<_> = (0..WRITERS)
                    .map(|w| {
                        let (written, records) = (&written, &records);
                        s.spawn(move || {
                            let mut random = Random(u64::from(round * WRITERS + w + 1) * 7919);
                            for n in 1..4000u64 {
                                // A slot of the writer's own, among the others'.
                                let slot = random.below(SLOTS / WRITERS) * WRITERS + w;
                                records[slot as usize].store(n, Relaxed);
                                written.insert(slot);
                            }
                        })
                    })
                    .collect();
                let taker = s.spawn(|| {
                    let mut seen = vec![0u64; SLOTS as usize];
                    loop {
                        let last = done.load(SeqCst);
                        for slot in written.take() {
                            seen[slot as usize] = records[slot as usize].load(Relaxed);
                        }
                        if last {
                            return seen;
                        }
                    }
                });
                writers.into_iter().for_each(|w| w.join().expect("no panic"));
                done.store(true, SeqCst);
                taker.join().expect("no panic")
            });
            for (slot, record) in records.iter().enumerate() {
                assert_eq!(seen[slot], record.load(Relaxed), "round {round}: slot {slot}");
            }
        }
    }
}
