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
/// A piece goes back as soon as less than this is left to promise. (The title asks for 6.1 GiB in one request, `leonida-hle`
/// `modules/xmem.rs`: with less than that left Windows would have to make the file larger again while the title waits, or
/// refuse what is held here for it. The file is made larger for all of [`MOST`] where Windows can promise 32 GiB or more in
/// all, and below that for as much as leaves this.)
const FREE: u64 = 8 * GIB;
/// Whatever is left by then goes back: the world is long up.
const LASTS: Duration = Duration::from_secs(600);

static HELD: AtomicU64 = AtomicU64::new(0);

/// Bytes of Windows' promise that are held here for the title: for whoever asks what is left, they are.
pub(crate) fn held() -> u64 {
    HELD.load(Relaxed)
}

/// What this process uses of the `committed` bytes Windows charges it with: not what is only held for the title. (The title is
/// told such a figure and goes by it: with up to [`MOST`] too much it believes it is far over its limit.)
pub fn used(committed: u64) -> u64 {
    used_beside(committed, held())
}

fn used_beside(committed: u64, held: u64) -> u64 {
    committed.saturating_sub(held)
}

/// How many pieces are taken so that `most` bytes can be promised, of which `left` can be as things are and `more` with a
/// larger page file. Where that is all Windows can promise, [`FREE`] of it stays: this program and every other one asks for
/// memory while it is taken. None where that is no more than there is already: the file would not grow by it.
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
    Some((left_now()?, crate::pipeline::page_files_may_grow()))
}

fn left_now() -> Option<u64> {
    Some(crate::low_commit::free_commit()?.saturating_sub(held()))
}

fn see_to(most: u64) {
    let Some((left, more)) = as_it_is() else { return };
    if let Some(why) = nothing(most, left, more) {
        tracing::info!("the page file: nothing is asked for ahead of the title: {why}");
        return;
    }
    let (began, wanted) = (Instant::now(), pieces(most, left, more));
    let mut held: Vec<Piece> = (0..wanted).map_while(|_| Piece::new()).collect();
    let [left, more, took, wanted] = [left, more, held.len() as u64 * PIECE, wanted * PIECE].map(|bytes| bytes >> 20);
    tracing::info!("the page file: made larger ahead of the title in {} ms: {took} of {wanted} MB asked for, with {left} MB left and {more} MB it may grow by", began.elapsed().as_millis());
    let (all, mut first) = (held.len(), None);
    while !held.is_empty() && began.elapsed() < LASTS {
        std::thread::sleep(Duration::from_millis(10));
        let Some(left) = left_now() else { break };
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
        assert_eq!(pieces(24 * GIB, 13 * GIB, 12 * GIB), 68, "as far as it may grow, and what stays free is not taken");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 4 * GIB), 0, "less than there is: it would not grow");
        assert_eq!(pieces(24 * GIB, GIB, 7 * GIB), 0, "that is all there is");
        assert_eq!(pieces(24 * GIB, 13 * GIB, 0), 0, "a page file of a fixed size");
        assert_eq!(pieces(0, 0, 4 * GIB), 0);
    }

    #[test]
    fn the_log_says_why_nothing_is_asked_for() {
        let why = |left, more| nothing(24 * GIB, left, more);
        assert_eq!(why(39 * GIB, 20 * GIB).unwrap(), "39936 MB can be promised as things are, and 24576 are seen to");
        assert_eq!(why(13 * GIB, 0).unwrap(), "13312 MB can be promised, and it may grow by 0 MB: too little beside the 8192 MB that stay free");
        assert_eq!(why(GIB, 7 * GIB).unwrap(), "1024 MB can be promised, and it may grow by 7168 MB: too little beside the 8192 MB that stay free");
        assert_eq!([why(13 * GIB, 30 * GIB), why(13 * GIB, 12 * GIB)], [None, None]);
    }

    /// The title asks for 6.1 GiB in one request: that has to be there while the rest is held.
    #[test]
    fn the_titles_largest_request_finds_room_beside_what_is_held() {
        let largest = 61 * GIB / 10;
        assert_eq!(stay(96, largest + GIB), 96 - 4, "it is there before it is asked for");
        assert!(FREE >= largest + GIB);
        let words = include_str!("../../leonida-hle/src/modules/xmem.rs");
        assert!(words.contains("the title asks for 6.1 GiB"));
    }

    /// Whoever says what this process uses leaves out what is only held: the title is told so, and the log says so.
    #[test]
    fn what_is_held_is_in_no_figure_of_what_is_used() {
        assert_eq!([used_beside(27 * GIB, 21 * GIB), used_beside(27 * GIB, 0), used_beside(GIB, 2 * GIB)], [6 * GIB, 27 * GIB, 0]);
        for (file, times) in [("src/host.rs", 1), ("src/copystat.rs", 1), ("src/ram.rs", 1), ("../leonida-hle/src/modules/xmem.rs", 1)] {
            let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
            let said: Vec<_> = text.lines().filter(|line| line.contains(".PagefileUsage as u64") || line.contains("= counters.PagefileUsage")).collect();
            assert_eq!(said.len(), times, "{file}: {said:?}");
            assert!(said.iter().all(|line| line.contains("page_file::used(")), "{file}: {said:?}");
        }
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
        assert_eq!((held(), used(GIB)), (some.len() as u64 * PIECE, GIB - some.len() as u64 * PIECE));
        drop(some);
        assert_eq!(held(), 0);
    }

    #[test]
    fn the_player_says_how_much() {
        assert_eq!([None, Some("0"), Some(" 8 "), Some("much"), Some("900")].map(asked), [24, 0, 8, 24, 64].map(|gib: u64| gib * GIB));
    }
}
