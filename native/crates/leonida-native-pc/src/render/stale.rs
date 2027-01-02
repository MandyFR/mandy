//! Textures of ours that nobody writes any more (`docs/PC_RENDER.md`, "Textures nobody writes").
//!
//! A texture the game draws into has memory from the first time something is done with it until the engine gives it up, and it gives up few: what the map,
//! a photograph, a scope or a lamp in some room once needed stays. A player's card had 1268 MiB of them after five minutes and 1794 after an hour and a
//! half. The log says how many are old, of which sizes, and how much of that is surely no part of the picture any more ([`over_with`]).
//!
//! In some starts the engine makes the pictures of a frame twice while it loads, draws one frame into the first set and keeps it: 250 MiB at 2560x1440,
//! 500 at 3840x2160.
//!
//! When there is not enough of the card's memory for everybody, Windows puts away what counts least, and what was ever drawn into counts more than all the
//! rest by itself: so the textures of the files went, which the picture is made of, and the forgotten ones stayed. What is surely over with counts least
//! instead. Nothing of it is lost, and it counts as before from the moment something is done with it again.
//! `LEONIDA_NATIVE_OVER_GOES_FIRST=0`: it counts as all others do.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Nobody wrote it for so many frames: two minutes at thirty a second. (Frames and not a clock: while the game stands still, nothing grows old.)
pub(super) const OLD: u32 = 3600;
/// A picture of the frame's size that is none of the frame's is over with sooner: the frame's own are written in every one.
pub(super) const OLD_PICTURE: u32 = 1200;
/// After so many frames they are looked for again.
const EVERY: u32 = 600;
/// Written lately: within so many.
const LATELY: u32 = 600;
const JUST_NOW: u32 = 30;
/// A size so many were written in lately is one of the frame's pictures, from this width on; what is square is as a rule a map of shadows or of the world.
const PICTURES: usize = 8;
const WIDE: u64 = 640;

/// Frames since the start.
static NOW: AtomicU32 = AtomicU32::new(0);

/// A frame ended. Its number, when it is time to look for old ones.
pub(super) fn frame() -> Option<u32> {
    let now = NOW.fetch_add(1, Relaxed) + 1;
    now.is_multiple_of(EVERY).then_some(now)
}

/// The number of the frame.
pub(super) fn now() -> u32 {
    NOW.load(Relaxed)
}

/// The world is being drawn: so many pictures as wide as a frame's were written just now. (While a menu stands before it, nothing says who is still read.)
pub(super) fn drawing(all: impl Iterator<Item = ([u64; 2], u32)>, now: u32) -> bool {
    all.filter(|(size, last)| size[0] >= WIDE && size[0] != size[1] && now.saturating_sub(*last) < JUST_NOW).take(PICTURES).count() == PICTURES
}

/// A size as the one it is counted with: the second set of pictures is rounded up to 32, 3840x2176 beside a frame of 3840x2160.
fn rounded(size: [u64; 2]) -> [u64; 2] {
    size.map(|n| n.next_multiple_of(32))
}

/// When something was last done with a texture.
pub(super) struct Used {
    last: AtomicU32,
    /// It counts least.
    least: AtomicBool,
}

impl Used {
    pub(super) fn now() -> Used {
        Used { last: AtomicU32::new(NOW.load(Relaxed)), least: AtomicBool::new(false) }
    }

    /// Something is written into it, or copied out of it. `true`: it counted least until now.
    #[inline]
    pub(super) fn again(&self) -> bool {
        let now = NOW.load(Relaxed);
        if self.last.load(Relaxed) != now {
            self.last.store(now, Relaxed);
        }
        self.least.load(Relaxed) && self.least.swap(false, Relaxed)
    }

    pub(super) fn last(&self) -> u32 {
        self.last.load(Relaxed)
    }

    pub(super) fn is_least(&self) -> bool {
        self.least.load(Relaxed)
    }

    /// It counts least from here on. `false`: it does so already.
    pub(super) fn goes_first(&self) -> bool {
        !self.least.swap(true, Relaxed)
    }

    #[cfg(test)]
    pub(super) fn was(&self, frame: u32) {
        self.last.store(frame, Relaxed);
    }
}

pub(super) fn is_old(last: u32, now: u32) -> bool {
    now.saturating_sub(last) >= OLD
}

/// A texture: where the engine has it in its memory (0: nobody knows), how much it takes there, its size, and when it was last written.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lies {
    pub(super) at: u64,
    pub(super) bytes: u64,
    pub(super) size: [u64; 2],
    pub(super) last: u32,
}

/// What pictures whose memory the engine lays over the same pages (`system::memory::pool_pages`) would do without if they shared the card's too: how many
/// of them have a page with another, and how many bytes that is. `all`: the pages of each, and the bytes it has on the card.
///
/// An estimate, and the most there is to win: over each page lies the largest part any of them has there, as if the card laid them out as the engine does.
pub(super) fn would_share(all: &[(Vec<u32>, u64)]) -> (usize, u64) {
    let mut pages: std::collections::HashMap<u32, (u32, u64)> = Default::default();
    let part = |pages: &[u32], card: u64| card / pages.len().max(1) as u64;
    for (its, card) in all {
        for page in its {
            let (n, most) = pages.entry(*page).or_default();
            (*n, *most) = (*n + 1, (*most).max(part(its, *card)));
        }
    }
    let have: u64 = all.iter().map(|(its, card)| part(its, *card) * its.len() as u64).sum();
    let needed: u64 = pages.values().map(|(_, most)| most).sum();
    (all.iter().filter(|(its, _)| its.iter().any(|page| pages[page].0 > 1)).count(), have - needed)
}

/// Which of these are no part of the picture any more:
///
/// * nobody wrote it for [`OLD`], and another was written since in the same memory of the engine's, so on the console nothing of it is left;
/// * nobody wrote it for [`OLD_PICTURE`], it is as large as the pictures a frame is made of ([`rounded`]), and is none of them. (One that is still shown, behind a
///   menu, is read once a frame.)
/// * nobody wrote it for [`OLD`], and it has the shape of the frame's pictures and is larger than any: the map and the menus draw into pictures of the
///   interface's size, 3840x2160 whatever the output has, and at 1920x1080 a player's card kept five of them, 169 MiB, while it was 150 over its memory.
///
/// All others may be read without being written: maps of shadows and of the world are.
pub(super) fn over_with(all: &[Lies], now: u32) -> Vec<bool> {
    // (As they are counted, the first of them as it is, and how many.)
    let mut sizes: Vec<([u64; 2], [u64; 2], usize)> = Vec::new();
    for l in all.iter().filter(|l| l.size[0] >= WIDE && l.size[0] != l.size[1] && now.saturating_sub(l.last) < LATELY) {
        match sizes.iter_mut().find(|(size, ..)| *size == rounded(l.size)) {
            Some((.., n)) => *n += 1,
            None => sizes.push((rounded(l.size), l.size, 1)),
        }
    }
    let picture = |l: &Lies| l.size[0] != l.size[1] && sizes.iter().any(|&(size, _, n)| size == rounded(l.size) && n >= PICTURES);
    // (Within a fiftieth: a frame of 1088 lines is one of 1080. Not of the rounded size: 1280x720 is counted as 1280x736, which has another shape.)
    let shaped = |a: [u64; 2], b: [u64; 2]| (a[0] * b[1]).abs_diff(a[1] * b[0]) * 50 <= a[0] * b[1];
    // (A screen is wider than high, and no more than four times.)
    let upright = |[wide, high]: [u64; 2]| wide > high && wide <= 4 * high;
    // (Of its own shape only: maps of shadows of 2048x128 or 1536x1748 are written in every frame too, and are no pictures.)
    let larger = |l: &Lies| {
        let mut frames = sizes.iter().filter(|&&(_, size, n)| n >= PICTURES && upright(size) && shaped(l.size, size)).map(|&(size, ..)| size).peekable();
        frames.peek().is_some() && frames.all(|frame| rounded(l.size)[0] > frame[0] && rounded(l.size)[1] > frame[1])
    };
    let over = |l: &Lies| l.at != 0 && all.iter().any(|o| o.last > l.last && o.at != 0 && o.at < l.at.saturating_add(l.bytes) && l.at < o.at.saturating_add(o.bytes));
    all.iter().map(|l| (now.saturating_sub(l.last) >= OLD_PICTURE && picture(l)) || (is_old(l.last, now) && (larger(l) || over(l)))).collect()
}

/// What counts most when the card has not enough for everybody (`LEONIDA_NATIVE_KEEP_ON_CARD`).
///
/// Of what is drawn into Windows puts the small ones away first. But a program that reads one of them over the bus takes several times as long, however small it is, and
/// they are little memory together. (A guess from other players' logs, so it is for trying. Origin: NOTICE.md.)
#[derive(Clone, Copy, Debug, PartialEq)]
enum Keeps {
    Nothing,
    /// `1`: pictures the card writes, of up to 16 MiB.
    Small,
    /// `2`: those of up to 64 MiB, and the memory of the engine's buffers.
    More,
}

fn keeps(said: Option<&str>) -> Keeps {
    match said.map(str::trim) {
        Some("1") => Keeps::Small,
        Some("2") => Keeps::More,
        _ => Keeps::Nothing,
    }
}

fn asked() -> Keeps {
    static ASKED: OnceLock<Keeps> = OnceLock::new();
    *ASKED.get_or_init(|| keeps(std::env::var("LEONIDA_NATIVE_KEEP_ON_CARD").ok().as_deref()))
}

/// Whether a texture of so many bytes, with these flags on the card, is one of those.
pub(super) fn goes_last(bytes: u64, flags: u32) -> bool {
    comes_first(asked(), bytes, flags)
}

/// Whether the memory of the engine's buffers is.
pub(super) fn buffers_go_last() -> bool {
    asked() == Keeps::More
}

fn comes_first(keeps: Keeps, bytes: u64, flags: u32) -> bool {
    const WRITTEN: i32 = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
    let most = match keeps {
        Keeps::Nothing => return false,
        Keeps::Small => 16 << 20,
        Keeps::More => 64 << 20,
    };
    flags & WRITTEN as u32 != 0 && bytes <= most
}

/// These count most.
pub(super) fn count_most(these: &[ID3D12Resource]) {
    rank(these, D3D12_RESIDENCY_PRIORITY_MAXIMUM);
}

/// These count least when the card has not enough for everybody, or as much as others that are drawn into.
pub(super) fn count(these: &[ID3D12Resource], least: bool) {
    rank(these, if least { D3D12_RESIDENCY_PRIORITY_MINIMUM } else { D3D12_RESIDENCY_PRIORITY_HIGH });
}

fn rank(these: &[ID3D12Resource], how: D3D12_RESIDENCY_PRIORITY) {
    let Some(one) = these.first() else { return };
    let how = vec![how; these.len()];
    let all: Vec<Option<ID3D12Pageable>> = these.iter().map(|r| r.cast().ok()).collect();
    let mut device: Option<ID3D12Device1> = None;
    // SAFETY: live textures with memory of their own; both lists live for the call. (If it fails they count as they did.)
    unsafe {
        if one.GetDevice(&mut device).is_ok()
            && let Some(device) = device
        {
            let _ = device.SetResidencyPriority(all.len() as u32, all.as_ptr(), how.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_IS: u32 = 10 * OLD;

    fn lies(at: u64, size: [u64; 2], ago: u32) -> Lies {
        Lies { at, bytes: size[0] * size[1] * 4, size, last: NOW_IS - ago }
    }

    #[test]
    fn what_lies_over_the_same_pages_would_be_there_once() {
        assert_eq!(would_share(&[]), (0, 0));
        assert_eq!(would_share(&[(vec![1, 2], 200), (vec![3], 150), (vec![], 70)]), (0, 0), "each its own");
        assert_eq!(would_share(&[(vec![1, 2], 200), (vec![2, 1], 300)]), (2, 200), "the larger one stays");
        // One over the ends of two others, which have none together.
        assert_eq!(would_share(&[(vec![1, 2], 200), (vec![2, 3], 200), (vec![3, 4], 200), (vec![5], 50)]), (3, 200));
    }

    #[test]
    fn small_pictures_the_card_writes_count_most_where_that_is_asked_for() {
        assert_eq!([None, Some("0"), Some(" 1 "), Some("2"), Some("3")].map(keeps), [Keeps::Nothing, Keeps::Nothing, Keeps::Small, Keeps::More, Keeps::Nothing]);
        const MIB: u64 = 1 << 20;
        // A target, depth, what shaders write, and a target they write.
        for flags in [1, 2, 4, 5] {
            let first = |keeps| [MIB / 16, 16 * MIB, 17 * MIB, 64 * MIB, 65 * MIB].map(|bytes| comes_first(keeps, bytes, flags));
            assert_eq!(first(Keeps::Nothing), [false; 5]);
            assert_eq!(first(Keeps::Small), [true, true, false, false, false]);
            assert_eq!(first(Keeps::More), [true, true, true, true, false]);
        }
        // What is only read (8: no shader reads it).
        assert!(!comes_first(Keeps::More, MIB, 0) && !comes_first(Keeps::More, MIB, 8));
    }

    /// The interface's pictures after the map was shown, at 2560x1440 from 1704x960, beside the wide maps of shadows every frame writes (sizes of a real run).
    #[test]
    fn maps_of_shadows_do_not_hide_what_is_larger_than_a_frame() {
        let mut all: Vec<Lies> = Vec::new();
        for (size, n) in [([1704, 960], 40), ([852, 480], 20), ([2048, 128], 9), ([1536, 1748], 12), ([1024, 2048], 10), ([2560, 1440], 6)] {
            all.extend((0..n).map(|_| lies(0, size, 1)));
        }
        let frame = all.len();
        all.extend((0..4).map(|_| lies(0, [3840, 2160], OLD)));
        all.push(lies(0, [3840, 2160], OLD - 1));
        all.push(lies(0, [4096, 256], OLD));
        let over = over_with(&all, NOW_IS);
        assert!(over[..frame].iter().all(|over| !over), "what is written stays");
        assert_eq!(over[frame..], [true, true, true, true, false, false]);
    }

    #[test]
    fn what_another_was_written_over_is_over_with() {
        let map = [1024, 1024];
        let all = [
            lies(0x1000_0000, map, OLD),
            // Written later, into the end of it.
            lies(0x1000_0000 + (4 << 20) - 0x1000, map, 5),
            // Behind both: nobody wrote there since.
            lies(0x1100_0000, map, 5 * OLD),
            // Written over by one that is old by now as well: that one is the last there and may be read.
            lies(0x1200_0000, map, 3 * OLD),
            lies(0x1200_0000, map, 2 * OLD),
            // Not old enough, and one whose place nobody knows.
            lies(0x1000_0000, map, OLD - 1),
            lies(0, map, 5 * OLD),
        ];
        assert_eq!(over_with(&all, NOW_IS), [true, false, false, true, false, false, false]);
    }

    #[test]
    fn an_old_picture_as_large_as_the_frames_is_over_with() {
        let (frame, other, map) = ([2560, 1440], [1920, 1080], [2048, 2048]);
        let mut all: Vec<Lies> = (0..PICTURES as u64).flat_map(|i| [lies(0, frame, 1), lies(0, map, 1), lies(0x10_0000 * i, [64, 32], 1)]).collect();
        // (Of the other size too few are written for it to be one of the frame's.)
        all.extend((1..PICTURES).map(|_| lies(0, other, 1)));
        let n = all.len();
        all.extend([lies(0, frame, OLD_PICTURE), lies(0, frame, OLD_PICTURE - 1), lies(0, map, 9 * OLD), lies(0, other, 9 * OLD), lies(0, [64, 32], 9 * OLD)]);
        let found = over_with(&all, NOW_IS);
        assert!(!found[..n].contains(&true));
        assert_eq!(found[n..], [true, false, false, false, false]);
    }

    #[test]
    fn an_old_picture_of_the_frames_shape_and_larger_is_over_with() {
        for frame in [[1920, 1080], [1920, 1088], [2560, 1440]] {
            let mut all = vec![lies(0, frame, 1); PICTURES];
            let interface = [3840, 2160];
            // The one that is drawn, one that was just now, an old one; an old sheet as wide and one as tall, a map, and a smaller picture.
            all.extend([lies(0, interface, 1), lies(0, interface, OLD - 1), lies(0, interface, OLD)]);
            all.extend([[4096, 1024], [2048, 8192], [4096, 4096], [1280, 720]].map(|size| lies(0, size, 9 * OLD)));
            assert_eq!(over_with(&all, NOW_IS)[PICTURES..], [false, false, true, false, false, false, false], "{frame:?}");
        }
        // Also of frames whose size is counted as one of another shape: 1280x736, 1504x864, 1152x640.
        for frame in [[1280, 720], [1484, 835], [1129, 635], [960, 540]] {
            let mut all = vec![lies(0, frame, 1); PICTURES];
            all.extend([lies(0, [3840, 2160], OLD), lies(0, [3840, 2160], OLD - 1), lies(0, [4096, 4096], 9 * OLD)]);
            assert_eq!(over_with(&all, NOW_IS)[PICTURES..], [true, false, false], "{frame:?}");
        }
        // With no frame being drawn nothing says how large its pictures are.
        assert_eq!(over_with(&[lies(0, [3840, 2160], 9 * OLD)], NOW_IS), [false]);
    }

    #[test]
    fn the_second_set_is_a_little_larger_than_the_frame() {
        for (frame, set, other) in [([3840, 2160], [3840, 2176], [3840, 2208]), ([1920, 1080], [1920, 1088], [1920, 1024]), ([2560, 1440], [2560, 1440], [2560, 1472])] {
            let mut all = vec![lies(0, frame, 1); PICTURES];
            all.extend([lies(0, set, OLD_PICTURE), lies(0, set, 1), lies(0, other, OLD_PICTURE)]);
            assert_eq!(over_with(&all, NOW_IS)[PICTURES..], [true, false, false], "{frame:?}");
        }
    }

    #[test]
    fn it_counts_as_before_once_something_is_done_with_it() {
        let used = Used::now();
        assert!(!used.again() && !used.is_least());
        assert!(used.goes_first() && !used.goes_first() && used.is_least());
        assert!(used.again() && !used.again() && !used.is_least());
    }
}
