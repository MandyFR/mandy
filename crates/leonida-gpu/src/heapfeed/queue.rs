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
    pub(super) seq: u64,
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
}
