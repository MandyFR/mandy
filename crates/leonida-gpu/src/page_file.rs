//! The page file made larger before the title needs it.
//!
//! Windows promises no more memory than the PC's own and the page files hold
//! (`crate::low_commit`). On a PC with 16 GB the loading of a save runs into
//! that. Windows then makes the page file larger in small steps, and whoever
//! asked waits for each. So what the title is going to ask for is asked for
//! here first, while it starts, and given back piece by piece as the title
//! asks. Nothing is ever written into it: it takes a promise, no memory.
//!
//! `LEONIDA_PAGE_FILE_AHEAD`: how many GiB are seen to, `0` none; by itself
//! [`MOST`].
//!
//! (After a port that measured 8.8 and 16.7 s of a picture that stood still as
//! the world came up; `native/NOTICE.md` says whose.)

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

/// (Windows' number: the crate has no name for it.)
const MEM_TOP_DOWN: u32 = 0x0010_0000;
const GIB: u64 = 1 << 30;
/// The game had 17 to 21 GiB in short drives, the card's included.
const MOST: u64 = 24;
const PIECE: u64 = 256 << 20;
/// A piece goes back as soon as less than this is left to promise.
const FREE: u64 = 3 * GIB;
/// Whatever is left by then goes back: the world is long up.
const LASTS: Duration = Duration::from_secs(600);

static HELD: AtomicU64 = AtomicU64::new(0);

/// Bytes of Windows' promise that are held here for the title: for whoever asks what is left, they are.
pub(crate) fn held() -> u64 {
    HELD.load(Relaxed)
}

/// How many pieces are taken so that `most` bytes can be promised, of which `left` can be as things are and `more` with a larger page file.
fn pieces(most: u64, left: u64, more: u64) -> u64 {
    if left >= most || more < PIECE { 0 } else { most.min(left.saturating_add(more)) / PIECE }
}

/// How many of `held` pieces stay with `left` bytes to promise.
fn stay(held: usize, left: u64) -> usize {
    held.saturating_sub(FREE.saturating_sub(left).div_ceil(PIECE) as usize)
}

/// A piece of a promise.
struct Piece(*mut core::ffi::c_void);

impl Piece {
    fn new() -> Option<Piece> {
        // (From the top: the title has places of its own further down.)
        // SAFETY: memory of our own, wherever there is room; nobody reads or writes it.
        let at = unsafe { VirtualAlloc(std::ptr::null(), PIECE as usize, MEM_RESERVE | MEM_COMMIT | MEM_TOP_DOWN, PAGE_READWRITE) };
        (!at.is_null()).then(|| {
            HELD.fetch_add(PIECE, Relaxed);
            Piece(at)
        })
    }
}

impl Drop for Piece {
    fn drop(&mut self) {
        HELD.fetch_sub(PIECE, Relaxed);
        // SAFETY: what `new` got, once.
        unsafe { VirtualFree(self.0, 0, MEM_RELEASE) };
    }
}

fn asked(said: Option<&str>) -> u64 {
    said.and_then(|gib| gib.trim().parse::<u64>().ok()).map_or(MOST, |gib| gib.min(64)) * GIB
}

/// Sees to it, on a thread of its own, that Windows can promise the title what it is going to ask for.
pub fn grow_ahead() {
    let most = asked(std::env::var("LEONIDA_PAGE_FILE_AHEAD").ok().as_deref());
    // (Under Wine there is no page file, and what it says of one is made up.)
    if most == 0 || crate::host::on_wine() {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("page file".into()).spawn(move || see_to(most)) {
        tracing::warn!("the page file is not made larger ahead of the title: {e}");
    }
}

/// What Windows can promise as things are, and what the page files may still grow by.
fn as_it_is() -> Option<(u64, u64)> {
    let left = crate::low_commit::free_commit()?.saturating_sub(held());
    Some((left, crate::pipeline::page_files_may_grow()))
}

fn see_to(most: u64) {
    let Some((left, more)) = as_it_is() else { return };
    let began = Instant::now();
    let mut held: Vec<Piece> = (0..pieces(most, left, more)).map_while(|_| Piece::new()).collect();
    if held.is_empty() {
        return;
    }
    let [left, more, took] = [left, more, held.len() as u64 * PIECE].map(|bytes| bytes >> 20);
    tracing::info!("the page file: made larger ahead of the title in {} ms: {took} MB asked for, with {left} MB left and {more} MB it may grow by", began.elapsed().as_millis());
    while !held.is_empty() && began.elapsed() < LASTS {
        std::thread::sleep(Duration::from_millis(10));
        let Some((left, _)) = as_it_is() else { break };
        held.truncate(stay(held.len(), left));
    }
    tracing::info!("the page file: all that was asked for ahead is given back, {} s after", began.elapsed().as_secs());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pc_that_lacks_it_asks_and_never_for_more_than_the_page_file_may_hold() {
        assert_eq!(pieces(24 * GIB, 39 * GIB, 20 * GIB), 0, "plenty");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 30 * GIB), 96);
        assert_eq!(pieces(24 * GIB, 13 * GIB, 4 * GIB), 68, "as far as it may grow");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 0), 0, "a page file of a fixed size");
        assert_eq!(pieces(0, 0, 4 * GIB), 0);
    }

    #[test]
    fn pieces_go_back_as_the_game_asks() {
        assert_eq!(stay(96, FREE), 96);
        assert_eq!(stay(96, FREE - 1), 95);
        assert_eq!(stay(96, FREE - 2 * PIECE), 94);
        assert_eq!(stay(5, 0), 0, "no more than there are");
    }

    #[test]
    fn a_piece_counts_while_it_is_held_and_no_longer() {
        // (The one test that holds any.)
        assert_eq!(held(), 0);
        let some: Vec<_> = (0..3).map_while(|_| Piece::new()).collect();
        assert_eq!(held(), some.len() as u64 * PIECE);
        drop(some);
        assert_eq!(held(), 0);
    }

    #[test]
    fn the_player_says_how_much() {
        assert_eq!([None, Some("0"), Some(" 8 "), Some("much"), Some("900")].map(asked), [24, 0, 8, 24, 64].map(|gib: u64| gib * GIB));
    }
}
