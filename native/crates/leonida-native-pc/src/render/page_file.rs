//! The page file made larger before the game needs it.
//!
//! Windows promises no more memory than the PC's own and the page files hold ([`super::promise`]). On a PC with 16 GB the loading of a save runs into
//! that. Windows then makes the page file larger in small steps, and whoever asked waits for each: a port measured 8.8 and 16.7 s of a picture that
//! stood still as the world came up. So what the game is going to ask for is asked for here first, while it starts, and given back piece by piece as
//! the game asks. Nothing is ever written into it: it takes a promise, no memory.
//!
//! `LEONIDA_NATIVE_PAGE_FILE_AHEAD`: how many GiB are seen to, `0` none; by itself [`MOST`].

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

/// Bytes of Windows' promise that are held here for the game: for whoever asks what is left, they are.
pub(crate) fn held() -> u64 {
    HELD.load(Relaxed)
}

/// How many pieces are taken so that `most` bytes can be promised, of which `left` can be as things are and `more` with a larger page file. Where that is
/// all Windows can promise, [`FREE`] of it stays: this program and every other one asks for memory while it is taken. None where that is no more than there
/// is already: the file would not grow by it.
fn pieces(most: u64, left: u64, more: u64) -> u64 {
    let take = most.min(left.saturating_add(more).saturating_sub(FREE));
    if take <= left { 0 } else { take / PIECE }
}

/// Why nothing is asked for ahead, for the log: a player's log says otherwise nothing of why it did not help.
fn nothing(most: u64, left: u64, more: u64) -> Option<String> {
    if pieces(most, left, more) != 0 {
        return None;
    }
    let [least, now, grows, free] = [most, left, more, FREE].map(|bytes| bytes >> 20);
    Some(if left >= most {
        format!("{now} MB can be promised as things are, and {least} are seen to")
    } else {
        format!("{now} MB can be promised, and it may grow by {grows} MB: too little beside the {free} MB that stay free")
    })
}

/// How many of `held` pieces stay with `left` bytes to promise.
fn stay(held: usize, left: u64) -> usize {
    held.saturating_sub(FREE.saturating_sub(left).div_ceil(PIECE) as usize)
}

/// A piece of a promise.
struct Piece(*mut core::ffi::c_void);

impl Piece {
    fn new() -> Option<Piece> {
        // (From the top: the game has places of its own further down.)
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

/// Sees to it, on a thread of its own, that Windows can promise the game what it is going to ask for.
pub(crate) fn grow_ahead() {
    let most = asked(std::env::var("LEONIDA_NATIVE_PAGE_FILE_AHEAD").ok().as_deref());
    // (Under Wine there is no page file, and what it says of one is made up.)
    if most == 0 || crate::panels::on_wine() {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("pc-page-file".into()).spawn(move || see_to(most)) {
        tracing::warn!("the page file is not made larger ahead of the game: {e}");
    }
}

fn see_to(most: u64) {
    let Some((left, more)) = super::promise::as_it_is() else { return };
    if let Some(why) = nothing(most, left, more) {
        tracing::info!("the page file: nothing is asked for ahead of the game: {why}");
        return;
    }
    let (began, wanted) = (Instant::now(), pieces(most, left, more));
    let mut held: Vec<Piece> = (0..wanted).map_while(|_| Piece::new()).collect();
    let [left, more, took, wanted] = [left, more, held.len() as u64 * PIECE, wanted * PIECE].map(|bytes| bytes >> 20);
    tracing::info!("the page file: made larger ahead of the game in {} ms: {took} of {wanted} MB asked for, with {left} MB left and {more} MB it may grow by", began.elapsed().as_millis());
    let (all, mut first) = (held.len(), None);
    while !held.is_empty() && began.elapsed() < LASTS {
        std::thread::sleep(Duration::from_millis(10));
        let Some((left, _)) = super::promise::as_it_is() else { break };
        held.truncate(stay(held.len(), left));
        if held.len() < all {
            first.get_or_insert_with(|| began.elapsed());
        }
    }
    let first = first.unwrap_or_else(|| began.elapsed());
    tracing::info!("the page file: all that was asked for ahead is given back, {} s after, the first of it {:.1} s after", began.elapsed().as_secs(), first.as_secs_f64());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pc_that_lacks_it_asks_and_never_for_more_than_the_page_file_may_hold() {
        assert_eq!(pieces(24 * GIB, 39 * GIB, 20 * GIB), 0, "plenty");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 30 * GIB), 96);
        assert_eq!(pieces(24 * GIB, 13 * GIB, 4 * GIB), 56, "as far as it may grow, and what stays free is not taken");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 3 * GIB), 0, "no more than there is: it would not grow");
        assert_eq!(pieces(24 * GIB, GIB, 2 * GIB), 0, "that is all there is");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 0), 0, "a page file of a fixed size");
        assert_eq!(pieces(0, 0, 4 * GIB), 0);
    }

    #[test]
    fn the_log_says_why_nothing_is_asked_for() {
        let why = |left, more| nothing(24 * GIB, left, more);
        assert_eq!(why(39 * GIB, 20 * GIB).unwrap(), "39936 MB can be promised as things are, and 24576 are seen to");
        assert_eq!(why(13 * GIB, 0).unwrap(), "13312 MB can be promised, and it may grow by 0 MB: too little beside the 3072 MB that stay free");
        assert_eq!(why(GIB, 2 * GIB).unwrap(), "1024 MB can be promised, and it may grow by 2048 MB: too little beside the 3072 MB that stay free");
        assert_eq!([why(13 * GIB, 30 * GIB), why(13 * GIB, 12 * GIB)], [None, None]);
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
