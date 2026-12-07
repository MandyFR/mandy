//! Upload memory for bytes the CPU sends to buffers in the card's memory.
//! A user cuts a piece of `n` bytes, writes the bytes into it, and queues a
//! copy out of it; the submission that takes the copy marks the piece taken
//! by its number. Pieces are cut from arenas of [`ARENA`] bytes, and an arena
//! is cut from again once nothing waits in it and the highest submission
//! that took a piece of it has finished. A piece of more than
//! [`ARENA_PIECE_MOST`] bytes is an upload buffer of its own, which the
//! caller retires once its copy is on a queue.
//!
//! Each user keeps its own [`Staging`] behind its own lock (the buffer
//! objects' uploads, `crate::shadow`; the fed heap, `crate::heapfeed`): the
//! arenas are written only under it.
//!
//! The lock protects the arenas; the host's call that makes upload memory is
//! made with no lock held, since the submitting thread waits for the users'
//! locks. So [`Staging::cut`] never makes memory: where no arena has room
//! and none is free, or the piece is a buffer of its own, it says what is
//! wanted ([`Want`]). The user lets its lock go, has it made
//! ([`Want::make`]), takes the lock again and cuts the piece from what was
//! made ([`Staging::cut_with`]). Arenas are only ever added: one made by a
//! thread that another thread's arena overtook meanwhile is a spare.
//!
//! What the users keep for it: a piece's bytes are read and its copy queued
//! in one section of the user's lock, the cut included, so that a later
//! copy holds later bytes whichever threads make them.
//!
//! A piece takes its bytes rounded up to 16 of its arena, or exactly its
//! bytes in an exact staging ([`Staging::exact`], the fed heap's).

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::host;

/// Bytes of an upload arena.
const ARENA: u64 = 16 << 20;
/// An upload of more than this gets a buffer of its own.
const ARENA_PIECE_MOST: u64 = 4 << 20;

/// Upload memory cut for one upload: the CPU writes the piece, and the
/// copy of the submission that takes it reads it.
pub(crate) struct Piece {
    pub(crate) buffer: ID3D12Resource,
    /// Where the piece begins in `buffer`.
    pub(crate) offset: u64,
    /// Where the CPU writes it (`buffer`'s mapping at `offset`).
    pub(crate) data: *mut u8,
    /// The arena it was cut from; none for a buffer of its own.
    pub(crate) arena: Option<usize>,
}

/// One arena of upload memory.
struct Arena {
    buffer: ID3D12Resource,
    data: *mut u8,
    /// Bytes cut since it was last (re)started.
    used: u64,
    /// Pieces cut and not yet taken by a submission.
    waiting: u32,
    /// The highest submission that took a piece of it: it is used again
    /// once that one has finished and nothing waits in it.
    sent_in: u64,
}

/// A user's arenas.
pub(crate) struct Staging {
    arenas: Vec<Arena>,
    /// The arena pieces are cut from now.
    current: Option<usize>,
    /// The name its arenas are given on the host.
    name: &'static str,
    /// Told of every upload buffer made: whether an arena, and its bytes.
    made: fn(bool, u64),
    /// Whether a piece takes exactly its bytes ([`Staging::exact`]); else
    /// they are rounded up to 16.
    exact: bool,
}

// SAFETY: the arenas' mappings are written only by the holder of the
// `Staging` (each user keeps it behind its own lock); D3D12 objects are
// free-threaded.
unsafe impl Send for Staging {}

impl Staging {
    /// No arenas yet. `name`: what its arenas are called on the host;
    /// `made`: told of each upload buffer made (whether an arena, bytes).
    pub(crate) const fn new(name: &'static str, made: fn(bool, u64)) -> Staging {
        Staging { arenas: Vec::new(), current: None, name, made, exact: false }
    }

    /// As [`Staging::new`], but a piece takes exactly its bytes of its arena
    /// (one byte for none): pieces cut one after the other from an arena
    /// touch, so their copies are one where their places touch too
    /// (`crate::copy_queue`). For pieces only a copy between buffers reads
    /// (`CopyBufferRegion`, which takes any offset and length).
    pub(crate) const fn exact(name: &'static str, made: fn(bool, u64)) -> Staging {
        Staging { arenas: Vec::new(), current: None, name, made, exact: true }
    }

    /// Upload memory for `len` bytes: from an arena, or a buffer of its own
    /// over [`ARENA_PIECE_MOST`]. Makes nothing: where that takes upload
    /// memory not yet made, what is wanted, which the caller makes with its
    /// lock let go and cuts from with [`Staging::cut_with`].
    pub(crate) fn cut(&mut self, len: u64) -> Result<Piece, Want> {
        let (name, made) = (self.name, self.made);
        let want = |own| Want { len, own, name, made };
        if len > ARENA_PIECE_MOST {
            return Err(want(true));
        }
        let piece = self.piece(len);
        if self.current.is_none_or(|i| self.arenas[i].used + piece > ARENA) {
            let finished = crate::host::finished_submission();
            let current = self.current;
            let free = self
                .arenas
                .iter()
                .enumerate()
                .position(|(i, a)| Some(i) != current && a.waiting == 0 && a.sent_in <= finished);
            let Some(i) = free else {
                return Err(want(false));
            };
            self.arenas[i].used = 0;
            self.current = Some(i);
        }
        Ok(self.cut_current(piece))
    }

    /// Upload memory for `len` bytes from `made` (a [`Want`]'s, made with
    /// no lock held): a buffer of its own is the piece; an arena is added
    /// to the arenas, becomes the current one if that has no room for the
    /// piece, and the piece is cut from the current one. `Err(made)`, with
    /// nothing changed, where `made` cannot hold the piece (an arena for a
    /// piece over [`ARENA_PIECE_MOST`], a buffer of its own shorter than
    /// `len`): never for the `len` of the [`Want`] it was made for. The
    /// caller drops it with its lock let go.
    pub(crate) fn cut_with(&mut self, len: u64, made: Made) -> Result<Piece, Made> {
        if made.own {
            if made.len < len {
                return Err(made);
            }
            return Ok(Piece { buffer: made.buffer, offset: 0, data: made.data, arena: None });
        }
        if len > ARENA_PIECE_MOST {
            return Err(made);
        }
        self.arenas.push(Arena { buffer: made.buffer, data: made.data, used: 0, waiting: 0, sent_in: 0 });
        let piece = self.piece(len);
        if self.current.is_none_or(|i| self.arenas[i].used + piece > ARENA) {
            self.current = Some(self.arenas.len() - 1);
        }
        Ok(self.cut_current(piece))
    }

    /// [`Staging::cut_with`] of `made` where there is some and it holds the
    /// piece, else [`Staging::cut`]. What of `made` is not used stays in it,
    /// for the caller to drop with its lock let go.
    pub(crate) fn cut_from(&mut self, len: u64, made: &mut Option<Made>) -> Result<Piece, Want> {
        match made.take().map(|m| self.cut_with(len, m)) {
            Some(Ok(piece)) => Ok(piece),
            Some(Err(m)) => {
                *made = Some(m);
                self.cut(len)
            }
            None => self.cut(len),
        }
    }

    /// The bytes of its arena a piece of `len` bytes takes: `len` (one for
    /// none) in an exact staging, else that rounded up to 16.
    fn piece(&self, len: u64) -> u64 {
        let len = len.max(1);
        if self.exact { len } else { len.next_multiple_of(16) }
    }

    /// A piece of `piece` bytes ([`Staging::piece`]) from the current arena,
    /// which has room for it.
    fn cut_current(&mut self, piece: u64) -> Piece {
        let i = self.current.expect("an arena with room is current");
        let a = &mut self.arenas[i];
        let at = a.used;
        a.used += piece;
        a.waiting += 1;
        // SAFETY: inside the arena's mapping (`ARENA` bytes).
        Piece { buffer: a.buffer.clone(), offset: at, data: unsafe { a.data.add(at as usize) }, arena: Some(i) }
    }

    /// A piece cut from arena `arena` (a [`Piece`]'s) is taken by
    /// submission `number`: the arena is used again once that one has
    /// finished. Nothing for a buffer of its own.
    pub(crate) fn taken(&mut self, arena: Option<usize>, number: u64) {
        if let Some(i) = arena {
            let a = &mut self.arenas[i];
            a.waiting = a.waiting.saturating_sub(1);
            a.sent_in = a.sent_in.max(number);
        }
    }
}

/// Upload memory a [`Staging::cut`] wants made: an arena, or a buffer of
/// its own of `len` bytes.
pub(crate) struct Want {
    len: u64,
    own: bool,
    name: &'static str,
    made: fn(bool, u64),
}

impl Want {
    /// Makes it on the host, with no lock of the user's held (the host's
    /// call may wait). `None` if the host made no upload buffer.
    pub(crate) fn make(self) -> Option<Made> {
        let host = host()?;
        let bytes = if self.own { self.len } else { ARENA };
        let (buffer, data) = host.upload_buffer(bytes)?;
        if !self.own {
            let name = self.name;
            crate::host::name(&buffer, || name.into());
        }
        (self.made)(!self.own, bytes);
        Some(Made { buffer, data, own: self.own, len: bytes })
    }
}

/// Upload memory made for a [`Want`], for [`Staging::cut_with`].
pub(crate) struct Made {
    buffer: ID3D12Resource,
    data: *mut u8,
    own: bool,
    len: u64,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    /// The bytes of an arena, and the most a piece cut from an arena takes, for the tests of the stagings' users.
    pub(crate) const ARENA_BYTES: u64 = ARENA;
    pub(crate) const PIECE_MOST: u64 = ARENA_PIECE_MOST;

    /// An arena of upload memory made on the software adapter, mapped, as [`Want::make`] makes one; and where the CPU
    /// writes it.
    pub(crate) fn warp_arena(device: &ID3D12Device) -> (Made, *mut u8) {
        let buffer =
            crate::copy_queue::tests::warp_buffer(device, D3D12_HEAP_TYPE_UPLOAD, ARENA, D3D12_RESOURCE_STATE_GENERIC_READ);
        let mut data = std::ptr::null_mut();
        // SAFETY: an upload buffer, mapped whole for as long as it lives.
        unsafe { buffer.Map(0, None, Some(&mut data)) }.expect("an upload buffer maps");
        let data = data.cast::<u8>();
        (Made { buffer, data, own: false, len: ARENA }, data)
    }

    fn none(_: bool, _: u64) {}

    /// Two consecutive cuts of 20 bytes: an exact staging (the fed heap's) cuts the second where the first ends, so
    /// that their copies can be one; a rounding one (the buffer objects') on 16 bytes, as before. A piece of no bytes
    /// takes one byte of an exact staging, 16 of a rounding one.
    #[test]
    fn an_exact_staging_cuts_a_piece_where_the_one_before_ends_and_a_rounding_one_on_16() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        // The second piece's offset; then where a piece of no bytes is cut, and the piece of one byte after it.
        for (mut staging, second, empty) in
            [(Staging::exact("test", none), 20, (40, 41)), (Staging::new("test", none), 32, (64, 80))]
        {
            let Ok(first) = staging.cut_with(20, warp_arena(&device).0) else { panic!("cut from the arena made") };
            let Ok(next) = staging.cut(20) else { panic!("cut from the current arena") };
            assert!(first.buffer == next.buffer && first.arena == next.arena, "one arena");
            assert_eq!((first.offset, next.offset), (0, second));
            let Ok(nothing) = staging.cut(0) else { panic!("cut from the current arena") };
            let Ok(after) = staging.cut(1) else { panic!("cut from the current arena") };
            assert_eq!((nothing.offset, after.offset), empty);
        }
    }

    /// With odd lengths an exact staging's arena is cut to its last byte and never twice over: each piece begins
    /// where the one before ends, a piece that would pass the arena's end is not cut from it, and an arena whose
    /// pieces wait, or were taken by a submission that has not finished, is not cut from again.
    #[test]
    fn an_exact_arena_takes_odd_pieces_to_its_last_byte_and_is_not_used_again_while_taken() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let mut staging = Staging::exact("test", none);
        let odd = ARENA_PIECE_MOST - 1;
        let cut = |staging: &mut Staging, len| staging.cut(len).unwrap_or_else(|_| panic!("room for {len} bytes"));
        let Ok(piece) = staging.cut_with(odd, warp_arena(&device).0) else { panic!("cut from the arena made") };
        let mut first = vec![piece];
        for _ in 0..3 {
            first.push(cut(&mut staging, odd));
        }
        for w in first.windows(2) {
            assert_eq!(w[1].offset, w[0].offset + odd, "no overlap, no gap");
        }
        // Four bytes are left: a piece of four ends at the arena's last byte, and there is no room after it.
        first.push(cut(&mut staging, 4));
        assert_eq!(first[4].offset, ARENA - 4);
        assert!(staging.cut(1).is_err(), "full: more upload memory is wanted");
        // A second arena takes the pieces from there, to its own last byte.
        let Ok(piece) = staging.cut_with(3, warp_arena(&device).0) else { panic!("cut from the arena made") };
        assert_eq!((piece.arena, piece.offset), (Some(1), 0));
        let mut second = vec![piece];
        for _ in 0..3 {
            second.push(cut(&mut staging, odd));
        }
        second.push(cut(&mut staging, ARENA_PIECE_MOST));
        assert_eq!(second[4].offset + ARENA_PIECE_MOST, ARENA);
        // The first arena's pieces wait: it is not cut from again.
        assert!(staging.cut(1).is_err(), "the first arena's pieces wait");
        // Taken by a submission that has not finished: still not.
        for p in &first {
            staging.taken(p.arena, u64::MAX);
        }
        assert!(staging.cut(1).is_err(), "the first arena's submission has not finished");
    }

    /// An arena all of whose pieces were taken by a submission that has finished (0: finished from the start) is cut
    /// from again, from its first byte, once the current one is full.
    #[test]
    fn an_arena_whose_pieces_went_with_a_finished_submission_is_cut_from_again() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let mut staging = Staging::exact("test", none);
        let most = ARENA_PIECE_MOST;
        let cut = |staging: &mut Staging| staging.cut(most).unwrap_or_else(|_| panic!("room for {most} bytes"));
        let Ok(piece) = staging.cut_with(most, warp_arena(&device).0) else { panic!("cut from the arena made") };
        let mut first = vec![piece];
        for _ in 0..3 {
            first.push(cut(&mut staging));
        }
        // The first arena is full: a second takes over, and is filled but for 5 bytes.
        let Ok(piece) = staging.cut_with(5, warp_arena(&device).0) else { panic!("cut from the arena made") };
        assert_eq!(piece.arena, Some(1));
        for _ in 0..3 {
            cut(&mut staging);
        }
        assert!(staging.cut(most).is_err(), "the first arena's pieces wait");
        for p in &first {
            staging.taken(p.arena, 0);
        }
        let again = cut(&mut staging);
        assert_eq!((again.arena, again.offset), (Some(0), 0));
    }
}
