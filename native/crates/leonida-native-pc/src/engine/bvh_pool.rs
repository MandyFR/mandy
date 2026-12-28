//! The retail RT scene allocator chooses a 384- or 1,024-entry pool for moving
//! objects. Use the large allocation on cards with at least 10 GiB, preserving
//! the requested tier's animated object filter and all other quality settings.
//! From a GPL-3.0-or-later port (NOTICE.md).
//!
//! At Low the engine also has room for the corners of moving objects that only a third of Medium's is: 1,048,576 a frame. Cars and people take theirs one
//! behind the other, and the first that does not fit fills the room up, so whoever comes behind it is in no reflection either. A card of 8 GB with memory
//! to spare gets Medium's room for them: 40 MiB, in two buffers the engine makes from this number right after it has set it.
//! `LEONIDA_NATIVE_BVH_LOW_CORNERS=0` keeps the engine's. (origin: NOTICE.md)

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use super::image;

const ROOMY_CARD: u64 = 10 << 30;
const LARGE_POOL_TIER: u32 = 3;
const SIZE_STRUCTURES_CALL: usize = 0x00bf_b0d8;
const SIZE_STRUCTURES: usize = 0x0325_e740;
const ANIMATED_OBJECT_FILTER: usize = 0x0840_d8e2;
const CALL: [u8; 5] = [0xe8, 0x63, 0x36, 0x66, 0x02];

// In addition to the call target, check the tier comparison, large-pool
// selector store and the independent animated-object filter store.
const GUARDS: &[(usize, &[u8])] = &[
    (SIZE_STRUCTURES_CALL, &CALL),
    (
        SIZE_STRUCTURES,
        &[0x48, 0x83, 0xec, 0x28, 0x83, 0xf9, 0x03, 0x74, 0x3e],
    ),
    (0x0325_e78c, &[0xc6, 0x05, 0x45, 0x20, 0x1c, 0x05, 0x01]),
    (
        0x0325_e824,
        &[
            0x88, 0x05, 0xb8, 0xf0, 0x1a, 0x05, 0x48, 0x83, 0xc4, 0x28, 0xc3,
        ],
    ),
];

/// For how many corners of moving objects a frame has room.
const CORNERS: usize = 0x0842_07dc;
/// How many of them are taken in this one so far.
const CORNERS_TAKEN: usize = 0x0840_d90c;
const LOW_CORNERS: u32 = 0x10_0000;
const MEDIUM_CORNERS: u32 = 0x30_0000;
/// Cards with less keep the engine's (one of 8 GB says a little under 8 GiB).
const CORNERS_CARD: u64 = 7 << 30;
/// So much has to be left on the card: as good as nothing is on it when the game begins, and the quality may be changed in play.
const CORNERS_LEFT: i64 = 1 << 30;
/// Who writes that number at Low and at Medium, the two buffers made from it, who asks for room, and who counts what is taken.
const CORNERS_GUARDS: &[(usize, &[u8])] = &[
    (0x0325_e759, &[0xc7, 0x05, 0x79, 0x20, 0x1c, 0x05, 0x00, 0x00, 0x10, 0x00]),
    (0x0325_e7d0, &[0xc7, 0x05, 0x02, 0x20, 0x1c, 0x05, 0x00, 0x00, 0x30, 0x00]),
    (0x00bf_b18e, &[0x8b, 0x15, 0x48, 0x56, 0x82, 0x07]),
    (0x00bf_b1fc, &[0x8b, 0x1d, 0xda, 0x55, 0x82, 0x07]),
    (
        0x0007_51c0,
        &[
            0x03, 0x0d, 0x46, 0x87, 0x39, 0x08, 0x8b, 0x05, 0x10, 0xb6, 0x3a, 0x08, 0x39, 0xc1, 0x76, 0x08, 0x89, 0x05, 0x36,
            0x87, 0x39, 0x08,
        ],
    ),
    (0x04ee_032a, &[0x8b, 0x3d, 0xdc, 0xd5, 0x52, 0x03]),
    (0x04ee_03b0, &[0x03, 0x7e, 0x1c, 0x89, 0x3d, 0x53, 0xd5, 0x52, 0x03]),
];

static BASE: AtomicUsize = AtomicUsize::new(0);

fn eligible(card_bytes: u64, enabled: bool) -> bool {
    enabled && card_bytes >= ROOMY_CARD
}

/// Whether a card of so many bytes is asked about the corners at all: one with 10 GiB has Ultra's room for them already.
fn small(card_bytes: u64, enabled: bool) -> bool {
    enabled && (CORNERS_CARD..ROOMY_CARD).contains(&card_bytes)
}

/// The room for corners where the engine has set `own` for `tier`. `taken`: what other programs hold of the card past the usual (nothing: nobody knows);
/// `left`: what the game can still put on it.
fn corners(tier: u32, own: u32, taken: Option<u64>, left: Option<i64>) -> u32 {
    let spare = taken == Some(0) && left.is_some_and(|left| left >= CORNERS_LEFT);
    if tier == 0 && own == LOW_CORNERS && spare { MEDIUM_CORNERS } else { own }
}

unsafe extern "system" fn size_small(tier: u32) {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the verified retail function, and the number it has just written, on its thread: the buffers are made from it behind this call.
    unsafe {
        let original: unsafe extern "system" fn(u32) = std::mem::transmute(base + SIZE_STRUCTURES);
        original(tier);
        if tier != 0 || !crate::render::finds_with_rays() {
            return;
        }
        let room = (base + CORNERS) as *mut u32;
        let own = room.read();
        let left = crate::render::card_memory_left().map(|(left, _)| left);
        let now = corners(tier, own, crate::system::taken_by_others(), left);
        if now != own {
            room.write(now);
        }
        let left = left.map_or("an unknown number of".into(), |left| (left >> 20).to_string());
        tracing::info!("BVH pool: room for {now} corners of moving objects a frame (the engine's: {own}), with {left} MiB left on the card");
    }
}

/// How full the room for corners gets on such a card, for the log.
struct Fill {
    looks: AtomicU64,
    full: AtomicU64,
    most: AtomicU32,
    room: AtomicU32,
}

static FILL: Fill = Fill::new();

impl Fill {
    const fn new() -> Fill {
        Fill { looks: AtomicU64::new(0), full: AtomicU64::new(0), most: AtomicU32::new(0), room: AtomicU32::new(0) }
    }

    fn saw(&self, taken: u32, room: u32) {
        if room == 0 {
            return;
        }
        self.looks.fetch_add(1, Ordering::Relaxed);
        // (What did not fit has filled it up: see above.)
        self.full.fetch_add(u64::from(taken >= room), Ordering::Relaxed);
        self.most.fetch_max(taken, Ordering::Relaxed);
        self.room.store(room, Ordering::Relaxed);
    }

    fn line(&self) -> String {
        let looks = self.looks.load(Ordering::Relaxed);
        if looks == 0 {
            return String::new();
        }
        let [most, room] = [&self.most, &self.room].map(|n| n.load(Ordering::Relaxed));
        format!("; corners of moving objects: at most {most} of {room} in a frame, full in {} of {looks}", self.full.load(Ordering::Relaxed))
    }
}

static WATCHED: AtomicUsize = AtomicUsize::new(0);

/// A frame's structure of instances is about to be built: all of its objects have taken their corners.
pub(crate) fn look_at_corners() {
    let base = WATCHED.load(Ordering::Acquire);
    if base != 0 {
        // SAFETY: two numbers of the mapped program's, whose code was compared ([`install`]).
        let [taken, room] = unsafe { [CORNERS_TAKEN, CORNERS].map(|at| ((base + at) as *const u32).read_volatile()) };
        FILL.saw(taken, room);
    }
}

/// What came of that; nothing before the first.
pub(crate) fn corners_line() -> String {
    FILL.line()
}

unsafe extern "system" fn size_structures(tier: u32) {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: verified retail call site and stores. The engine sizes the whole
    // pool itself. Do not raise a counter without allocating its backing store.
    unsafe {
        let original: unsafe extern "system" fn(u32) = std::mem::transmute(base + SIZE_STRUCTURES);
        original(LARGE_POOL_TIER);
        ((base + ANIMATED_OBJECT_FILTER) as *mut u8).write(u8::from(tier == LARGE_POOL_TIER));
    }
}

/// # Safety
/// The title is mapped at base, hash verified, before startup.
pub(super) unsafe fn install(hash: &str, base: usize, card_bytes: u64) {
    let large = eligible(card_bytes, super::enabled("LEONIDA_NATIVE_BVH_LARGE_POOL"));
    let small = small(card_bytes, super::enabled("LEONIDA_NATIVE_BVH_LOW_CORNERS"));
    if hash != image::BUILD || base == 0 || !(large || small) {
        return;
    }
    let guards = GUARDS.iter().chain(if small { CORNERS_GUARDS } else { &[] });
    for &(rva, bytes) in guards {
        if !image::matches(base, rva, bytes) {
            tracing::warn!(
                "BVH pool: unexpected bytes at title+{rva:#x}, keeping the original pool"
            );
            return;
        }
    }
    BASE.store(base, Ordering::Release);
    // SAFETY: verified original call, same signature, no running title threads.
    match unsafe {
        leonida_native_loader::call_site(
            base + SIZE_STRUCTURES_CALL,
            &CALL,
            if small { size_small as *const () as usize } else { size_structures as *const () as usize },
        )
    } {
        Ok(()) if small => WATCHED.store(base, Ordering::Release),
        Ok(()) => tracing::info!(
            "BVH pool: 1024 moving objects, {} MiB of dedicated memory",
            card_bytes >> 20
        ),
        Err(why) => tracing::warn!("BVH pool: keeping the original pool: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_gets_mediums_room_for_corners_only_where_the_card_has_it() {
        let cards = [0, 6 << 30, 8188 << 20, ROOMY_CARD - 1, ROOMY_CARD, 24 << 30];
        assert_eq!(cards.map(|card| small(card, true)), [false, false, true, true, false, false]);
        assert!(!small(8188 << 20, false));
        assert!(cards.iter().all(|&card| !(small(card, true) && eligible(card, true))), "one call, one of them");
        let room = |tier, taken, left| corners(tier, LOW_CORNERS, taken, left);
        assert_eq!(room(0, Some(0), Some(CORNERS_LEFT)), MEDIUM_CORNERS);
        for (taken, left) in [(Some(1), Some(CORNERS_LEFT)), (None, Some(CORNERS_LEFT)), (Some(0), Some(CORNERS_LEFT - 1)), (Some(0), Some(-1)), (Some(0), None)] {
            assert_eq!(room(0, taken, left), LOW_CORNERS, "{taken:?} {left:?}");
        }
        assert_eq!([1, 2, 3].map(|tier| room(tier, Some(0), Some(i64::MAX))), [LOW_CORNERS; 3]);
        // Nothing but the engine's own number for Low is changed, so it never gets smaller.
        assert_eq!([0, MEDIUM_CORNERS, 0x60_0000].map(|own| corners(0, own, Some(0), Some(i64::MAX))), [0, MEDIUM_CORNERS, 0x60_0000]);
    }

    #[test]
    fn the_line_says_how_full_the_room_for_corners_was() {
        let fill = Fill::new();
        fill.saw(7, 0);
        assert_eq!(fill.line(), "", "there is no room before the engine has made it");
        [10, LOW_CORNERS, 20].iter().for_each(|&taken| fill.saw(taken, LOW_CORNERS));
        assert_eq!(fill.line(), "; corners of moving objects: at most 1048576 of 1048576 in a frame, full in 1 of 3");
    }

    /// `LEONIDA_GAME_DIR=<the game's folder>`: the program is only read.
    #[test]
    fn the_program_has_the_code_this_goes_by() {
        let Some(file) = std::env::var_os("LEONIDA_GAME_DIR").and_then(|dir| std::fs::read(std::path::Path::new(&dir).join(crate::title::PROGRAM)).ok()) else {
            println!("SKIP: LEONIDA_GAME_DIR has no {}", crate::title::PROGRAM);
            return;
        };
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let half = |at: usize| usize::from(u16::from_le_bytes(file[at..at + 2].try_into().unwrap()));
        let header = word(0x3c);
        let sections = header + 24 + half(header + 20);
        let of = |rva: usize| {
            let own = (0..half(header + 6)).map(|n| sections + 40 * n).find(|&s| (word(s + 12)..word(s + 12) + word(s + 16)).contains(&rva)).expect("a section");
            word(own + 20) + rva - word(own + 12)
        };
        for &(rva, bytes) in GUARDS.iter().chain(CORNERS_GUARDS) {
            assert_eq!(&file[of(rva)..][..bytes.len()], bytes, "+{rva:#x}");
        }
        // Both say how far it is to the number from where they end.
        for (rva, bytes) in &CORNERS_GUARDS[..2] {
            let far = i32::from_le_bytes(bytes[2..6].try_into().unwrap());
            assert_eq!((rva + bytes.len()).wrapping_add_signed(far as isize), CORNERS);
        }
    }

    #[test]
    fn small_or_unknown_cards_keep_their_own_pool_even_when_enabled() {
        for bytes in [0, 6 << 30, 8 << 30, ROOMY_CARD - 1] {
            assert!(!eligible(bytes, true));
        }
        for bytes in [ROOMY_CARD, 12 << 30, 32 << 30] {
            assert!(eligible(bytes, true));
            assert!(!eligible(bytes, false));
        }
        assert_eq!(
            SIZE_STRUCTURES_CALL + 5 + u32::from_le_bytes(CALL[1..].try_into().unwrap()) as usize,
            SIZE_STRUCTURES
        );
    }
}
