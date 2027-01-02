//! Textures short of room keep the detail they were given while what is on its way has its place.
//!
//! While not all textures fit, the engine shares out their room anew in every frame (title+0x1B2CD0; docs/PC_SYSTEM.md, "The budgets are kept to"). What a
//! thing's level costs it reckons against what its textures have at that moment, so what was given before and has not come yet is in it. But where several
//! things stand for one texture that is on its way, leaving it as it is is reckoned once for each of them, and lowering it as nothing. So a pass finds room
//! that is not there and gives levels, the next finds that it was too much and takes them back, and the one after that has the same room again: the same
//! textures are finer and coarser in turn, many times a second. Most are still on the card when they are wanted again.
//!
//! Here the room is reckoned with each texture that is on its way once. While that is not too much, and not [`SPARE`] or more to give either, the levels stay
//! as they are; for [`AGAIN`] at the most, so that what matters now gets its turn. Too much is taken away at once, and much room given at once, by the
//! engine's own pass. Where it does not run, as all textures fit, nothing is different.
//!
//! `LEONIDA_NATIVE_STEADY_DETAIL=0`: shared out in every frame, as the engine has it.
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use super::Function;

const SWITCH: &str = "LEONIDA_NATIVE_STEADY_DETAIL";

/// Less than this is not worth sharing out anew: one step of the largest textures is 16 MiB. While the engine is pressed it stays 32 MiB under its room, and
/// it is not pressed any more once it is 64 under (`system/aim.rs`, `Press`): what stays here must not come to that.
const SPARE: i64 = 24 << 20;
/// The levels stay for so many milliseconds at the most.
const AGAIN: u64 = 1000;
/// The log says it once in so many, and only if something stayed.
const SAYS: u64 = 30_000;

/// What shares out the room, with the groups of what is shown; its one caller is the pass. (push r15, r14, r12, rsi, rdi, rbp, rbx)
const SHARES: Function = Function { rva: 0x3E4_4840, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] };
/// Where that asks how much room there is: the pool's size, or what ours says in its place where the budgets are kept to (`system/streamed.rs`).
const ASKS: usize = 0x3E4_48A0;
/// How many bytes a texture (its word) has with a level. It only reads.
const LARGE: usize = 0x3E4_2FC0;
/// At which level the last pass ended; [`PLENTY`]: everything had what it has a use for.
const ENDED: usize = 0x6C3_92E8;
const PLENTY: u8 = 4;
/// Bytes in use of what is streamed, of all kinds, and how many the pass stays under its room.
const USED: usize = 0x98D_26D8;
const MARGIN: usize = 0x98C_C298;
/// Where the engine's textures are, 16 bytes each and numbered from 1, and the first of each of the lists of those on their way. (The last list has those
/// that are given up, and nothing is on its way for them.)
const TEXTURES: usize = 0x98C_C2D0;
const LISTS: usize = 0x98D_26A8;
const MANY_LISTS: usize = 5;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ITS: AtomicUsize = AtomicUsize::new(0);
static SHARED: LazyLock<Shared> = LazyLock::new(|| Shared { began: Instant::now(), last: AtomicU64::new(0), all: 0.into(), stayed: 0.into(), said: 0.into() });

struct Shared {
    began: Instant,
    /// When the room was shared out last, and when the log said so (milliseconds).
    last: AtomicU64,
    said: AtomicU64,
    /// How often it was to be, and how often the levels stayed.
    all: AtomicU64,
    stayed: AtomicU64,
}

/// Whether the levels stay: `room` bytes are left with all that is on its way, and the last time was `since` milliseconds ago. (The room is asked for last:
/// it is a walk through the lists.)
fn stays(ended: u8, since: u64, room: impl FnOnce() -> i64) -> bool {
    ended < PLENTY && since < AGAIN && (0..SPARE).contains(&room())
}

impl Shared {
    /// Whether the levels stay at `now`; if not, they are shared out now.
    fn stay(&self, ended: u8, room: impl FnOnce() -> i64, now: u64) -> bool {
        self.all.fetch_add(1, Relaxed);
        if !stays(ended, now.saturating_sub(self.last.load(Relaxed)), room) {
            self.last.store(now, Relaxed);
            return false;
        }
        self.stayed.fetch_add(1, Relaxed);
        if now.saturating_sub(self.said.load(Relaxed)) >= SAYS {
            self.said.store(now, Relaxed);
            tracing::info!("the engine: {}", self.line());
        }
        true
    }

    fn line(&self) -> String {
        let [all, stayed] = [&self.all, &self.stayed].map(|n| n.load(Relaxed));
        format!("the room for textures was to be shared out anew {all} times, and {stayed} times what they had been given fitted and stayed")
    }
}

/// How many bytes more there are when all that is on its way has arrived: of every kind together, and of plain textures, which are kind 0. `lists`: the first
/// of each list, a number at every other half word; `textures`: where they are; `large`: how many bytes the one with this word has with a level.
///
/// # Safety
/// The lists are the engine's or made like them: chains of numbers that end with nought, and nobody writes them now.
unsafe fn on_their_way(lists: *const u16, textures: *const [u32; 4], large: impl Fn(u32, u8) -> i64) -> [i64; 2] {
    let mut more = [0; 2];
    if textures.is_null() {
        return more;
    }
    for list in 0..MANY_LISTS {
        // SAFETY: by contract. (No more than there are numbers, should a chain ever go in a circle.)
        unsafe {
            let mut next = lists.add(2 * list).read_volatile();
            for _ in 0..u16::MAX {
                let Some(place) = usize::from(next).checked_sub(1) else { break };
                let [links, word, _, last] = textures.add(place).read_volatile();
                let level = |bit: u32| (word >> bit) as u8 & 7;
                // (Bits 23 to 25: what it is to have; 26 to 28: what it has.)
                let by = large(word, level(23)) - large(word, level(26));
                more[0] += by;
                more[1] += if last >> 19 & 15 == 0 { by } else { 0 };
                next = (links >> 16) as u16;
            }
        }
    }
    more
}

/// Where a call (`E8` and four bytes) goes to.
///
/// # Safety
/// The five bytes at `call` can be read.
unsafe fn goes_to(call: usize) -> usize {
    // SAFETY: by contract.
    let by = unsafe { ((call + 1) as *const i32).read_unaligned() };
    (call + 5).wrapping_add_signed(by as isize)
}

/// The room there is once everything on its way has arrived. What we say there is for the engine is for plain textures, less what other kinds have past
/// their own budgets; what the pool has is for all of them. So what comes of other kinds takes room, and what goes of them makes none.
///
/// # Safety
/// The engine's program is mapped at `base`, and this is the thread that shares out.
unsafe fn room(base: usize) -> i64 {
    // SAFETY: words and functions of the engine's. This thread calls them itself, and nobody else writes the lists and the textures meanwhile. (Others change
    // how much is in use: then this time is like one a moment before or after.)
    unsafe {
        let may_have: unsafe extern "system" fn() -> i64 = std::mem::transmute(goes_to(base + ASKS));
        let large: unsafe extern "system" fn(u32, u8) -> i64 = std::mem::transmute(base + LARGE);
        let word = |at: usize| ((base + at) as *const i64).read_volatile();
        let on_their_way = on_their_way((base + LISTS) as _, word(TEXTURES) as _, |word, level| large(word, level));
        may_have().saturating_sub(word(USED)).saturating_sub(word(MARGIN)).saturating_sub(on_their_way[0].max(on_their_way[1]))
    }
}

/// Before the engine's.
///
/// # Safety
/// The engine calls this with its groups, on the thread of its pass.
unsafe extern "system" fn shares(groups: usize) {
    let base = BASE.load(Relaxed);
    // SAFETY: a byte of the engine's.
    let ended = unsafe { ((base + ENDED) as *const u8).read_volatile() };
    // SAFETY: by contract.
    if SHARED.stay(ended, || unsafe { room(base) }, SHARED.began.elapsed().as_millis() as u64) {
        return;
    }
    // SAFETY: the engine's own function, with what it was called with.
    unsafe {
        let its: unsafe extern "system" fn(usize) = std::mem::transmute(ITS.load(Relaxed));
        its(groups)
    }
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    if !super::enabled(SWITCH) {
        return tracing::info!("textures short of room are shared out anew in every frame ({SWITCH})");
    }
    BASE.store(base, Relaxed);
    LazyLock::force(&SHARED);
    // SAFETY: by contract; the bytes are compared, and ours has the function's signature.
    if let Err(why) = unsafe { super::before(base, &SHARES, shares as *const () as usize, &ITS, "the sharing out of textures' room") } {
        tracing::warn!("{why}; it is done in every frame, as the engine has it");
    }
}

#[cfg(test)]
#[path = "steady_detail_tests.rs"]
mod tests;
