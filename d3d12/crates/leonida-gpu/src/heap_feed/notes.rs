//! The notes of the fed heap: the ranges the title's hooks announce, kept without a lock and without an allocation
//! until a thread of ours takes them (`super::drain`).
//!
//! A bounded ring of [`Note`]s, written by any thread and read by one at a time (Vyukov's bounded queue, with one
//! reader): a writer claims the next place by a compare-and-swap of `head`, fills it and publishes it by storing
//! its sequence in Release; the reader takes the places in order, each once its sequence says it is published
//! (Acquire), and gives it back for the next round by its sequence again. A full ring refuses the note
//! ([`Notes::push`] is false): the caller falls back to syncing the whole fed part, never loses the range.
//!
//! The pure parts the feed builds on are here too, tested without a GPU: joining the ranges taken
//! ([`join_in_place`]) and cutting away the card's own ([`for_each_left`]).

use std::sync::atomic::{AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

/// One announced range: title memory `[at, at + len)`, final for the reason `event`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) at: u64,
    pub(crate) len: u64,
    pub(crate) event: u8,
}

/// A place of the ring. `seq` is the round it is free for (`pos`) or published at (`pos + 1`).
struct Slot {
    seq: AtomicU64,
    at: AtomicU64,
    /// The length in the low 48 bits, the event above.
    len_event: AtomicU64,
}

/// The ring (see the module).
pub(crate) struct Notes {
    slots: Box<[Slot]>,
    mask: u64,
    /// The next place a writer claims.
    head: AtomicU64,
    /// The next place the reader takes (only the reader moves it; atomic for `Sync`).
    tail: AtomicU64,
}

/// Spins on a place claimed but not published before [`Notes::drain`] yields.
const SPINS: u32 = 64;

const LEN_BITS: u32 = 48;
const LEN_MASK: u64 = (1 << LEN_BITS) - 1;

impl Notes {
    /// A ring of `capacity` notes, rounded up to a power of two (at least 2). Allocates: made once, before any
    /// hook writes.
    pub(crate) fn new(capacity: usize) -> Notes {
        let capacity = capacity.max(2).next_power_of_two();
        let slots = (0..capacity as u64).map(|i| Slot { seq: AtomicU64::new(i), at: AtomicU64::new(0), len_event: AtomicU64::new(0) }).collect();
        Notes { slots, mask: capacity as u64 - 1, head: AtomicU64::new(0), tail: AtomicU64::new(0) }
    }

    pub(crate) fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Notes `[at, at + len)` for `event`, on any thread: no lock, no allocation. False when the ring is full.
    pub(crate) fn push(&self, at: u64, len: u64, event: u8) -> bool {
        let mut pos = self.head.load(Relaxed);
        loop {
            let slot = &self.slots[(pos & self.mask) as usize];
            let seq = slot.seq.load(Acquire);
            match seq.wrapping_sub(pos) as i64 {
                0 => match self.head.compare_exchange_weak(pos, pos.wrapping_add(1), Relaxed, Relaxed) {
                    Ok(_) => {
                        slot.at.store(at, Relaxed);
                        slot.len_event.store(len.min(LEN_MASK) | (u64::from(event) << LEN_BITS), Relaxed);
                        slot.seq.store(pos.wrapping_add(1), Release);
                        return true;
                    }
                    Err(now) => pos = now,
                },
                // The place still holds a note of the round before: full.
                d if d < 0 => return false,
                // Another writer took it: on to the head as it is now.
                _ => pos = self.head.load(Relaxed),
            }
        }
    }

    /// The note at the tail if it is published (the reader only).
    fn take(&self) -> Option<Note> {
        let pos = self.tail.load(Relaxed);
        let slot = &self.slots[(pos & self.mask) as usize];
        if slot.seq.load(Acquire) != pos.wrapping_add(1) {
            return None;
        }
        let at = slot.at.load(Relaxed);
        let len_event = slot.len_event.load(Relaxed);
        slot.seq.store(pos.wrapping_add(self.mask).wrapping_add(1), Release);
        self.tail.store(pos.wrapping_add(1), Relaxed);
        Some(Note { at, len: len_event & LEN_MASK, event: (len_event >> LEN_BITS) as u8 })
    }

    /// Every note claimed before this call, in order, to `each` (one reader at a time: the caller holds the lock
    /// that says so). A place claimed but not yet published is waited for: its writer is between two stores.
    /// Returns how many.
    pub(crate) fn drain(&self, mut each: impl FnMut(Note)) -> usize {
        let until = self.head.load(Acquire);
        let mut n = 0;
        let mut spins = 0u32;
        while self.tail.load(Relaxed) != until {
            match self.take() {
                Some(note) => {
                    each(note);
                    n += 1;
                    spins = 0;
                }
                // A writer between its claim and its publication: a few spins, then the processor is given up
                // (it may have been descheduled there).
                None => {
                    spins += 1;
                    if spins < SPINS {
                        std::hint::spin_loop();
                    } else {
                        std::thread::yield_now();
                    }
                }
            }
        }
        n
    }

    /// Notes waiting (claimed, not yet taken).
    pub(crate) fn waiting(&self) -> u64 {
        self.head.load(Relaxed).wrapping_sub(self.tail.load(Relaxed))
    }
}

/// Ranges `[start, end)` sorted and joined where they touch or overlap (empty ones dropped), in place: the
/// vector's memory is kept.
pub(crate) fn join_in_place(ranges: &mut Vec<(u64, u64)>) {
    ranges.retain(|&(a, b)| b > a);
    ranges.sort_unstable();
    let mut kept = 0usize;
    for i in 0..ranges.len() {
        let (a, b) = ranges[i];
        if kept > 0 && a <= ranges[kept - 1].1 {
            ranges[kept - 1].1 = ranges[kept - 1].1.max(b);
        } else {
            ranges[kept] = (a, b);
            kept += 1;
        }
    }
    ranges.truncate(kept);
}

/// The pieces of `[from, to)` left out of the sorted, disjoint ranges `holes`, to `each`, in order.
pub(crate) fn for_each_left(from: u64, to: u64, holes: &[(u64, u64)], mut each: impl FnMut(u64, u64)) {
    // The first hole that may touch: the ones ending before `from` are passed over at once.
    let first = holes.partition_point(|&(_, b)| b <= from);
    let mut at = from;
    for &(a, b) in &holes[first..] {
        if a >= to {
            break;
        }
        if a > at {
            each(at, a);
        }
        at = at.max(b);
        if at >= to {
            return;
        }
    }
    if at < to {
        each(at, to);
    }
}

/// The ranges, sorted and joined, widened to whole pages of `page` bytes (cut to `[lo, hi)`) where a page holds
/// more than one of them or they cover at least `share` percent of it; joined again.
pub(crate) fn widen_to_pages(ranges: &mut Vec<(u64, u64)>, page: u64, share: u64, lo: u64, hi: u64) {
    if ranges.is_empty() || page == 0 {
        return;
    }
    // Per page touched, in order: (page, ranges, bytes).
    let mut pages: Vec<(u64, u32, u64)> = Vec::new();
    for &(a, b) in ranges.iter() {
        let mut at = a;
        while at < b {
            let p = at / page;
            let end = ((p + 1) * page).min(b);
            match pages.last_mut() {
                Some((q, n, bytes)) if *q == p => {
                    *n += 1;
                    *bytes += end - at;
                }
                _ => pages.push((p, 1, end - at)),
            }
            at = end;
        }
    }
    for (p, n, bytes) in pages {
        if n > 1 || bytes * 100 >= page * share {
            let (a, b) = ((p * page).max(lo), ((p + 1) * page).min(hi));
            if b > a {
                ranges.push((a, b));
            }
        }
    }
    join_in_place(ranges);
}

/// A copy into the card buffer: `len` bytes from offset `from` of source `source` (0: the upload ring; else the
/// buffer of its own, by a key) to offset `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) source: usize,
    pub(crate) from: u64,
    pub(crate) to: u64,
    pub(crate) len: u64,
}

/// The copies of one submit, joined where both their sources and their destinations follow each other, each with
/// the index of its first copy. In the order of their destinations when no two destinations overlap; else in their
/// own order (a later copy of the same bytes must stay later), neighbours only joined. Gaps are not filled: the
/// bytes between two announced ranges may be ones only the card holds (what shaders wrote in the fed heap is not
/// read back), and a copy of title memory over them would undo those writes.
pub(crate) fn coalesce(pieces: &[Piece]) -> Vec<(Piece, usize)> {
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|&i| (pieces[i].to, i));
    let disjoint = order.windows(2).all(|w| pieces[w[0]].to + pieces[w[0]].len <= pieces[w[1]].to);
    if !disjoint {
        order.sort_unstable();
    }
    let mut joined: Vec<(Piece, usize)> = Vec::with_capacity(pieces.len());
    for i in order {
        let p = pieces[i];
        if p.len == 0 {
            continue;
        }
        match joined.last_mut() {
            Some((q, _)) if q.source == p.source && q.from + q.len == p.from && q.to + q.len == p.to => q.len += p.len,
            _ => joined.push((p, i)),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn notes_come_out_in_order_and_a_full_ring_refuses() {
        let notes = Notes::new(4);
        assert_eq!(notes.capacity(), 4);
        for i in 0..4 {
            assert!(notes.push(0x1000 * i, 0x10 + i, i as u8));
        }
        assert!(!notes.push(0xdead, 1, 0), "full");
        assert_eq!(notes.waiting(), 4);
        let mut seen = Vec::new();
        assert_eq!(notes.drain(|n| seen.push(n)), 4);
        assert_eq!(seen[3], Note { at: 0x3000, len: 0x13, event: 3 });
        assert!(seen.windows(2).all(|w| w[0].at < w[1].at));
        // The places are free again, round after round.
        for round in 0..10u64 {
            assert!(notes.push(round, 1, 9));
            assert!(notes.push(round, 2, 10));
            let mut got = Vec::new();
            notes.drain(|n| got.push((n.at, n.len, n.event)));
            assert_eq!(got, [(round, 1, 9), (round, 2, 10)]);
        }
        assert_eq!(notes.waiting(), 0);
        assert_eq!(notes.drain(|_| panic!("empty")), 0);
    }

    #[test]
    fn a_long_length_and_the_event_share_a_word() {
        let notes = Notes::new(2);
        assert!(notes.push(1, 174 << 20, 14));
        let mut got = None;
        notes.drain(|n| got = Some(n));
        assert_eq!(got, Some(Note { at: 1, len: 174 << 20, event: 14 }));
    }

    #[test]
    fn many_writers_lose_nothing_the_ring_took() {
        const WRITERS: u64 = 8;
        const EACH: u64 = 20_000;
        let notes = Arc::new(Notes::new(1 << 10));
        let refused = Arc::new(AtomicU64::new(0));
        let writers: Vec<_> = (0..WRITERS)
            .map(|w| {
                let (notes, refused) = (notes.clone(), refused.clone());
                std::thread::spawn(move || {
                    for i in 0..EACH {
                        while !notes.push(w << 32 | i, 1, w as u8) {
                            refused.fetch_add(1, Relaxed);
                            std::thread::yield_now();
                        }
                    }
                })
            })
            .collect();
        // One reader while they write: each writer's notes come in its order, none twice, none lost.
        let mut next = [0u64; WRITERS as usize];
        let mut total = 0;
        while total < WRITERS * EACH {
            total += notes.drain(|n| {
                let w = (n.at >> 32) as usize;
                assert_eq!(n.event as usize, w);
                assert_eq!(n.at & 0xffff_ffff, next[w], "writer {w} out of order");
                next[w] += 1;
            }) as u64;
        }
        for w in writers {
            w.join().unwrap();
        }
        assert!(next.iter().all(|&n| n == EACH));
        assert_eq!(notes.waiting(), 0);
    }

    #[test]
    fn ranges_taken_are_joined_where_they_touch() {
        let mut r = vec![(0x300, 0x400), (0x100, 0x180), (0x180, 0x200), (0x150, 0x160), (0x900, 0x900), (0x400, 0x410), (0x500, 0x510)];
        let capacity = r.capacity();
        join_in_place(&mut r);
        assert_eq!(r, [(0x100, 0x200), (0x300, 0x410), (0x500, 0x510)]);
        assert_eq!(r.capacity(), capacity);
        let mut none: Vec<(u64, u64)> = vec![(5, 5)];
        join_in_place(&mut none);
        assert!(none.is_empty());
        // Many small notes of one page become one copy.
        let mut page: Vec<(u64, u64)> = (0..64).rev().map(|i| (i * 64, i * 64 + 64)).collect();
        join_in_place(&mut page);
        assert_eq!(page, [(0, 4096)]);
    }

    #[test]
    fn copies_contiguous_in_source_and_destination_are_joined_in_destination_order() {
        let p = |source, from, to, len| Piece { source, from, to, len };
        // Two drains: the ring's bytes follow each other, the destinations interleave.
        let copies = [p(0, 0, 0x2000, 0x100), p(0, 0x100, 0x1000, 0x80), p(0, 0x180, 0x1080, 0x80), p(0, 0x200, 0x2100, 0x40)];
        let joined: Vec<Piece> = coalesce(&copies).into_iter().map(|(q, _)| q).collect();
        // 0x1000 and 0x1080: both sides follow; 0x2000 then 0x2100 follow on the card and in the ring (0x0..0x100,
        // 0x200): not in the ring, kept apart.
        assert_eq!(joined, [p(0, 0x100, 0x1000, 0x100), p(0, 0, 0x2000, 0x100), p(0, 0x200, 0x2100, 0x40)]);
        // A source of its own does not join the ring.
        let joined = coalesce(&[p(0, 0, 0, 0x10), p(7, 0x10, 0x10, 0x10)]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[1].1, 1);
        // A gap is not filled.
        assert_eq!(coalesce(&[p(0, 0, 0, 0x10), p(0, 0x20, 0x20, 0x10)]).len(), 2);
    }

    #[test]
    fn busy_pages_are_taken_whole() {
        const P: u64 = 0x1_0000;
        // Page 0: two ranges; page 1: one small range; page 2: one range of a third; page 3: cut by the end.
        let mut r = vec![(0x100, 0x200), (0x800, 0x900), (P + 0x10, P + 0x20), (2 * P, 2 * P + P / 3), (3 * P + 0x10, 3 * P + 0x8000)];
        widen_to_pages(&mut r, P, 25, 0x40, 3 * P + 0x9000);
        assert_eq!(r, [(0x40, P), (P + 0x10, P + 0x20), (2 * P, 3 * P + 0x9000)]);
        let mut none: Vec<(u64, u64)> = Vec::new();
        widen_to_pages(&mut none, P, 25, 0, 4 * P);
        assert!(none.is_empty());
    }

    #[test]
    fn overlapping_copies_keep_their_order() {
        let p = |source, from, to, len| Piece { source, from, to, len };
        // The same bytes noted twice: the later copy stays later.
        let copies = [p(0, 0x400, 0x100, 0x80), p(0, 0x0, 0x0, 0x40), p(0, 0x40, 0x100, 0x10)];
        let joined: Vec<usize> = coalesce(&copies).into_iter().map(|(_, i)| i).collect();
        assert_eq!(joined, [0, 1, 2]);
    }

    #[test]
    fn the_cards_own_ranges_are_left_out() {
        let holes = [(0x100, 0x200), (0x300, 0x400)];
        let left = |from, to, holes: &[(u64, u64)]| {
            let mut v = Vec::new();
            for_each_left(from, to, holes, |a, b| v.push((a, b)));
            v
        };
        assert_eq!(left(0, 0x500, &holes), [(0, 0x100), (0x200, 0x300), (0x400, 0x500)]);
        assert_eq!(left(0x120, 0x180, &holes), []);
        assert_eq!(left(0x180, 0x320, &holes), [(0x200, 0x300)]);
        assert_eq!(left(0x400, 0x410, &holes), [(0x400, 0x410)]);
        assert_eq!(left(0x1000, 0x1010, &holes), [(0x1000, 0x1010)]);
        assert_eq!(left(0, 0x10, &[]), [(0, 0x10)]);
    }
}
