//! What the fed heap's announcements leave between two drains: the copies
//! queued ([`Queued`]) and the upload memory cut for them ([`Cut`]).
//!
//! An announcement of [`SHARED_MOST`] bytes or less takes its upload memory
//! from a piece of [`SHARED`] bytes that many of them fill one behind the
//! other ([`Queue::room`]), so that thousands of small writes a frame cut,
//! reference and give back some tens of pieces instead of one each. Its
//! bytes still go where they went: straight from title memory into upload
//! memory, by the announcing thread.
//!
//! A drain's copies are then grouped ([`settle`]): of bytes several write, the
//! last one's alone are copied, so no two copies of a drain write the same
//! byte and they can go to the card in the order they lie in, as one run.
//!
//! Nothing here knows Direct3D: `B` is the upload buffer, a number in the
//! tests.

/// Bytes of an upload piece small announcements share.
pub(super) const SHARED: u64 = 64 << 10;
/// An announcement of more than this has an upload piece of its own.
pub(super) const SHARED_MOST: u64 = 8 << 10;

/// A piece of upload memory cut for copies queued (`crate::staging::Piece`).
pub(crate) struct Cut<B> {
    pub(crate) buffer: B,
    /// The arena it was cut from; none for a buffer of its own.
    pub(crate) arena: Option<usize>,
    pub(crate) bytes: u64,
}

/// A copy queued: `len` bytes from `offset` of the buffer of piece `piece`
/// (of those queued beside it) to offset `at` of the card buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Queued {
    pub(crate) piece: u32,
    pub(crate) offset: u64,
    pub(crate) at: u64,
    pub(crate) len: u64,
    /// Its number among the copies of all lanes: that of its last
    /// announcement, where it joins several.
    pub(crate) seq: u64,
}

impl Queued {
    /// The length of this copy and `next` as one, where `next`'s bytes lie
    /// right behind this one's at both ends (`same_buffer`: in the upload
    /// memory too). No gap is ever filled.
    pub(super) fn joined(&self, next: &Queued, same_buffer: bool) -> Option<u64> {
        (same_buffer
            && self.offset.checked_add(self.len) == Some(next.offset)
            && self.at.checked_add(self.len) == Some(next.at))
        .then(|| self.len.checked_add(next.len))
        .flatten()
    }
}

/// Where an announcement's bytes go ([`Queue::room`]).
pub(super) struct Place {
    pub(super) piece: u32,
    /// In the piece's buffer.
    pub(super) offset: u64,
    /// The same place as the CPU writes it.
    pub(super) data: *mut u8,
}

/// The piece small announcements share now.
struct Shared {
    piece: u32,
    /// Where it begins in its buffer, and as the CPU writes it.
    offset: u64,
    data: usize,
    used: u64,
}

pub(super) struct Queue<B> {
    pub(super) copies: Vec<Queued>,
    pub(super) pieces: Vec<Cut<B>>,
    shared: Option<Shared>,
    /// Announcements that took room of a shared piece, since the last drain.
    pub(super) in_shared: u64,
}

impl<B: PartialEq> Queue<B> {
    pub(super) const fn new() -> Self {
        Queue { copies: Vec::new(), pieces: Vec::new(), shared: None, in_shared: 0 }
    }

    /// Upload memory for `len` bytes. With `share`, a small announcement's is
    /// the next of the shared piece; where that has no room (or with `fresh`:
    /// the caller brings memory made for this range, which is to be used) a
    /// new one is cut. `cut(bytes)`: a piece of that many bytes, its offset in
    /// its buffer and where the CPU writes it; on its error nothing changed.
    pub(super) fn room<E>(
        &mut self,
        len: u64,
        share: bool,
        fresh: bool,
        cut: impl FnOnce(u64) -> Result<(Cut<B>, u64, *mut u8), E>,
    ) -> Result<Place, E> {
        if !share || len > SHARED_MOST {
            let (cut, offset, data) = cut(len)?;
            return Ok(Place { piece: self.keep(cut), offset, data });
        }
        // On 16 bytes, as pieces cut one by one lie.
        let room = len.next_multiple_of(16);
        if fresh || self.shared.as_ref().is_none_or(|s| s.used + room > SHARED) {
            let (cut, offset, data) = cut(SHARED)?;
            let piece = self.keep(cut);
            self.shared = Some(Shared { piece, offset, data: data as usize, used: 0 });
        }
        let shared = self.shared.as_mut().expect("a shared piece with room");
        let at = shared.used;
        shared.used += room;
        self.in_shared += 1;
        Ok(Place {
            piece: shared.piece,
            offset: shared.offset + at,
            data: (shared.data + at as usize) as *mut u8,
        })
    }

    fn keep(&mut self, cut: Cut<B>) -> u32 {
        let piece = self.pieces.len() as u32;
        self.pieces.push(cut);
        piece
    }

    /// Queues the copy of `len` bytes at `place` to `at`, numbered `seq`: more
    /// of the copy queued last where it lies right behind it at both ends and
    /// no other lane queued one between them, which might write bytes of
    /// either.
    pub(super) fn push(&mut self, place: &Place, at: u64, len: u64, seq: u64) {
        let next = Queued { piece: place.piece, offset: place.offset, at, len, seq };
        if let Some(last) = self.copies.last_mut()
            && last.seq + 1 == seq
        {
            let pieces = &self.pieces;
            let same = last.piece == next.piece
                || pieces[last.piece as usize].buffer == pieces[next.piece as usize].buffer;
            if let Some(len) = last.joined(&next, same) {
                (last.len, last.seq) = (len, seq);
                return;
            }
        }
        self.copies.push(next);
    }

    /// Everything queued since the last drain goes into `all`. The shared
    /// piece goes with it: the next announcement cuts another, since this
    /// one is given back by the submission that takes it.
    pub(super) fn take_into(&mut self, all: &mut Gathered<B>) {
        #[cfg(test)]
        super::tests::hook::before_lane();
        self.shared = None;
        all.in_shared += std::mem::take(&mut self.in_shared);
        if self.copies.is_empty() {
            return;
        }
        let before = all.pieces.len() as u32;
        all.pieces.append(&mut self.pieces);
        all.copies.extend(self.copies.drain(..).map(|q| Queued { piece: before + q.piece, ..q }));
        all.lanes += 1;
        // The room stays for the next drain's, but for a burst's.
        self.copies.shrink_to(1 << 14);
    }
}

/// What a drain takes from the lanes.
pub(super) struct Gathered<B> {
    pub(super) copies: Vec<Queued>,
    pub(super) pieces: Vec<Cut<B>>,
    pub(super) in_shared: u64,
    /// Lanes that had copies.
    lanes: u32,
}

impl<B> Gathered<B> {
    pub(super) fn with_room(copies: usize) -> Self {
        Gathered { copies: Vec::with_capacity(copies), pieces: Vec::new(), in_shared: 0, lanes: 0 }
    }

    /// The copies in the order of their numbers, as one lane's are.
    pub(super) fn in_order(&mut self) {
        if self.lanes > 1 {
            self.copies.sort_unstable_by_key(|q| q.seq);
        }
    }
}

/// [`settle`] may cut one copy in two for this many queued.
const CUTS: usize = 16;

/// `copies` (in any order) as copies that write no byte twice, in the order
/// they lie in the card buffer: each byte from the copy of the highest number
/// among those that write it, which leaves the bytes that running them in the
/// order of their numbers leaves. Copies that then lie one behind the other at
/// both ends are one (`same`: whether two pieces are of one buffer). A byte no
/// copy writes is in none of them: what lies between two writes is not known
/// to be what the card holds, and stays as it is there.
///
/// `None` where that cuts copies in more than one for [`CUTS`] queued (a long
/// one with short ones over it is cut at each), which would be more copies
/// than the runs they spare are worth: the caller runs them in order.
pub(crate) fn settle(copies: &[Queued], same: impl Fn(u32, u32) -> bool) -> Option<Vec<Queued>> {
    let mut lying = copies.to_vec();
    lying.sort_unstable_by_key(|q| q.at);
    let mut out: Vec<Queued> = Vec::with_capacity(copies.len());
    // Which have a part in `out`, and the parts past each one's first.
    let mut shown = vec![false; lying.len()];
    let mut cuts = 0;
    let mut emit = |i: usize, from: u64, to: u64| {
        let q = &lying[i];
        let part = Queued { offset: q.offset + (from - q.at), at: from, len: to - from, ..*q };
        if let Some(last) = out.last_mut()
            && let Some(len) =
                last.joined(&part, last.piece == part.piece || same(last.piece, part.piece))
        {
            last.len = len;
            return;
        }
        out.push(part);
        cuts += usize::from(std::mem::replace(&mut shown[i], true));
    };
    // The copies begun and perhaps not ended at `at`, the last queued on top;
    // everything below `at` is out.
    let mut open: std::collections::BinaryHeap<(u64, usize)> = std::collections::BinaryHeap::new();
    let mut at = 0;
    for i in 0..=lying.len() {
        let stop = lying.get(i).map_or(u64::MAX, |q| q.at);
        while let Some(&(_, top)) = open.peek() {
            let q = &lying[top];
            let end = q.at + q.len;
            if end <= at {
                open.pop();
            } else if at < stop {
                emit(top, at, end.min(stop));
                at = end.min(stop);
            } else {
                break;
            }
        }
        let Some(q) = lying.get(i) else { break };
        at = stop;
        let end = q.at + q.len;
        if open.is_empty() && lying.get(i + 1).is_none_or(|next| next.at >= end) {
            // Alone over its bytes, as most are.
            emit(i, at, end);
            at = end;
        } else {
            open.push((q.seq, i));
        }
    }
    (cuts * CUTS <= copies.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Upload memory of the tests: arenas of [`ARENA`] bytes, cut as
    /// `crate::staging::Staging` cuts them.
    struct Arenas {
        memory: Vec<Vec<u8>>,
        used: u64,
        waiting: Vec<u32>,
        cuts: u64,
    }

    const ARENA: u64 = 256 << 10;

    impl Arenas {
        fn new() -> Self {
            Arenas { memory: Vec::new(), used: ARENA, waiting: Vec::new(), cuts: 0 }
        }

        fn cut(&mut self, bytes: u64) -> Result<(Cut<usize>, u64, *mut u8), ()> {
            let room = bytes.max(1).next_multiple_of(16);
            if self.used + room > ARENA {
                self.memory.push(vec![0xEE; ARENA as usize]);
                self.waiting.push(0);
                self.used = 0;
            }
            let i = self.memory.len() - 1;
            let offset = self.used;
            self.used += room;
            self.waiting[i] += 1;
            self.cuts += 1;
            let data = self.memory[i][offset as usize..].as_mut_ptr();
            Ok((Cut { buffer: i, arena: Some(i), bytes }, offset, data))
        }
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    #[test]
    fn copies_join_only_where_both_ends_touch() {
        let q = |offset, at, len| Queued { piece: 0, offset, at, len, seq: 0 };
        assert_eq!(q(0, 1024, 256).joined(&q(256, 1280, 512), true), Some(768));
        // The upload memory is padded to 16 bytes: no join across the pad.
        assert_eq!(q(0, 1024, 20).joined(&q(32, 1044, 16), true), None);
        // A gap in the card buffer is never written.
        assert_eq!(q(0, 1024, 256).joined(&q(256, 1280 + 64, 256), true), None);
        // The same bytes again are another copy.
        assert_eq!(q(0, 1024, 256).joined(&q(256, 1024, 256), true), None);
        assert_eq!(q(0, 1024, 256).joined(&q(256, 1280, 256), false), None);
    }

    /// Random announcements with a piece each and through shared pieces: the
    /// card buffer holds the same bytes, every piece cut is given back once,
    /// and no announcement writes another's upload memory.
    #[test]
    fn shared_pieces_send_the_same_bytes_with_fewer_cuts() {
        const HEAP: usize = 1 << 16;
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut cuts = [0u64; 2];
        for _ in 0..40 {
            let writes: Vec<(u64, u64, u8)> = (0..1 + random.below(600))
                .map(|i| {
                    let most = if random.below(20) == 0 { 2 * SHARED_MOST } else { 300 };
                    let len = 1 + random.below(most);
                    (random.below(HEAP as u64 - len), len, i as u8)
                })
                .collect();
            let mut expected = vec![0u8; HEAP];
            for &(at, len, value) in &writes {
                expected[at as usize..(at + len) as usize].fill(value);
            }
            for share in [false, true] {
                let (mut arenas, mut queue) = (Arenas::new(), Queue::<usize>::new());
                let mut card = vec![0u8; HEAP];
                let mut seq = 0;
                for chunk in writes.chunks(97) {
                    for &(at, len, value) in chunk {
                        let fresh = value % 50 == 49;
                        let place = queue.room(len, share, fresh, |n| arenas.cut(n)).unwrap();
                        // SAFETY: `len` bytes cut for this write alone.
                        unsafe { std::ptr::write_bytes(place.data, value, len as usize) };
                        queue.push(&place, at, len, seq);
                        seq += 1;
                    }
                    let mut all = Gathered::with_room(0);
                    queue.take_into(&mut all);
                    let Gathered { copies, pieces, .. } = all;
                    for c in &copies {
                        let from = &arenas.memory[pieces[c.piece as usize].buffer];
                        card[c.at as usize..(c.at + c.len) as usize]
                            .copy_from_slice(&from[c.offset as usize..(c.offset + c.len) as usize]);
                    }
                    for p in &pieces {
                        arenas.waiting[p.arena.unwrap()] -= 1;
                    }
                    assert!(queue.copies.is_empty() && queue.pieces.is_empty());
                }
                assert!(card == expected, "share {share}");
                assert!(arenas.waiting.iter().all(|&w| w == 0));
                cuts[usize::from(share)] += arenas.cuts;
            }
        }
        assert!(cuts[1] * 5 < cuts[0], "{cuts:?}");
    }

    #[test]
    fn a_failed_cut_changes_nothing() {
        let mut queue = Queue::<usize>::new();
        for len in [8, SHARED_MOST + 1] {
            assert!(queue.room(len, true, false, |_| Err(())).is_err());
            assert!(queue.pieces.is_empty() && queue.shared.is_none() && queue.in_shared == 0);
        }
    }

    /// Two lanes: copies join only when numbered one behind the other, and a
    /// drain puts them in the order of their numbers, so bytes announced again
    /// on another lane are written last by the last announcement.
    #[test]
    fn a_copy_of_another_lane_between_two_keeps_them_apart() {
        let mut arenas = Arenas::new();
        let mut lanes = [Queue::<usize>::new(), Queue::new()];
        let mut write = |lane: usize, at: u64, seq: u64| {
            let place = lanes[lane].room(16, true, false, |n| arenas.cut(n)).unwrap();
            lanes[lane].push(&place, at, 16, seq);
        };
        write(0, 0, 0);
        write(0, 16, 1); // joins 0
        write(1, 24, 2); // over a part of 1 and of 3
        write(0, 32, 3); // touches 1 at both ends, numbered past 2: apart
        write(1, 40, 4);
        let mut all = Gathered::with_room(0);
        for lane in &mut lanes {
            lane.take_into(&mut all);
        }
        all.in_order();
        let got: Vec<_> = all.copies.iter().map(|q| (q.at, q.len, q.seq, q.piece)).collect();
        assert_eq!(got, [(0, 32, 1, 0), (24, 16, 2, 1), (32, 16, 3, 0), (40, 16, 4, 1)]);
        assert_eq!((all.pieces.len(), all.in_shared), (2, 5));
    }

    /// The bytes `copies` leave in a card buffer of `size` bytes, run in the
    /// order given: byte `o` of piece `p` is a value of its own.
    fn run(copies: &[Queued], size: usize) -> Vec<u32> {
        let mut card = vec![u32::MAX; size];
        for q in copies {
            for i in 0..q.len {
                card[(q.at + i) as usize] = q.piece << 20 | (q.offset + i) as u32;
            }
        }
        card
    }

    fn copy(piece: u32, at: u64, len: u64, seq: u64) -> Queued {
        Queued { piece, offset: 0, at, len, seq }
    }

    #[test]
    fn the_last_copy_of_a_byte_is_the_one_kept() {
        let never = |_, _| false;
        let spans = |v: Option<Vec<Queued>>| {
            v.map(|v| v.iter().map(|q| (q.piece, q.offset, q.at, q.len)).collect::<Vec<_>>())
        };
        // Written again whole, earlier and later in the order given.
        assert_eq!(spans(settle(&[copy(0, 8, 8, 5), copy(1, 8, 8, 6)], never)), Some(vec![(1, 0, 8, 8)]));
        assert_eq!(spans(settle(&[copy(1, 8, 8, 6), copy(0, 8, 8, 5)], never)), Some(vec![(1, 0, 8, 8)]));
        // Over its end, and over its start.
        let (a, b) = (copy(0, 0, 8, 1), copy(1, 4, 8, 2));
        assert_eq!(spans(settle(&[a, b], never)), Some(vec![(0, 0, 0, 4), (1, 0, 4, 8)]));
        let (a, b) = (copy(0, 0, 8, 2), copy(1, 4, 8, 1));
        assert_eq!(spans(settle(&[a, b], never)), Some(vec![(0, 0, 0, 8), (1, 4, 8, 4)]));
        // An older one inside a newer one; the newer one stays whole.
        assert_eq!(spans(settle(&[copy(0, 0, 16, 2), copy(1, 4, 4, 1)], never)), Some(vec![(0, 0, 0, 16)]));
        // A newer one inside an older one cuts it: refused, unless among
        // enough others.
        let mut cut = vec![copy(0, 0, 16, 1), copy(1, 4, 4, 2)];
        assert_eq!(settle(&cut, never), None);
        cut.extend((0..14).map(|i| copy(2, 20 + 10 * i, 4, 3 + i)));
        let first = [(0, 0, 0, 4), (1, 0, 4, 4), (0, 8, 8, 8), (2, 0, 20, 4)];
        assert_eq!(spans(settle(&cut, never)).unwrap()[..4], first);
        // Touching: joined where the upload memory touches too; a gap never.
        let (a, b) = (copy(0, 0, 8, 1), Queued { offset: 8, ..copy(0, 8, 8, 9) });
        assert_eq!(spans(settle(&[b, a], never)), Some(vec![(0, 0, 0, 16)]));
        let b = Queued { offset: 8, ..copy(0, 9, 8, 9) };
        assert_eq!(settle(&[a, b], never).unwrap().len(), 2);
        assert_eq!(settle(&[], never), Some(vec![]));
    }

    /// Random drains, the lanes' copies in any order: grouped, they leave the
    /// bytes that running them one by one in the order of their numbers
    /// leaves; they lie in order, write no byte twice and write none that no
    /// copy wrote.
    #[test]
    fn grouped_copies_leave_the_same_bytes() {
        let mut random = Random(0xD1B5_4A32_D192_ED03);
        let (mut refused, mut fewer) = (0, 0);
        for trial in 0..6000 {
            let size = 64 + random.below(4000);
            let most = [8, 40, 300][trial % 3].min(size);
            let mut copies: Vec<Queued> = (0..random.below(120))
                .map(|seq| {
                    // Some touch or write again what one before wrote.
                    let len = 1 + random.below(most);
                    copy(random.below(5) as u32, random.below(size - len + 1), len, seq)
                })
                .collect();
            for (i, q) in copies.iter_mut().enumerate() {
                q.offset = 4096 + 320 * i as u64;
            }
            let expected = run(&copies, size as usize);
            for i in (1..copies.len()).rev() {
                copies.swap(i, random.below(i as u64 + 1) as usize);
            }
            let Some(grouped) = settle(&copies, |_, _| false) else {
                refused += 1;
                continue;
            };
            assert!(grouped.is_sorted_by(|a, b| a.at + a.len <= b.at));
            assert!(grouped.iter().all(|q| q.len > 0));
            assert!(run(&grouped, size as usize) == expected, "trial {trial}");
            fewer += usize::from(grouped.len() < copies.len());
        }
        assert!(refused > 100 && fewer > 1000, "{refused} {fewer}");
    }
}
