//! The title's compute queue with more recording threads than the build's five. By itself on NVIDIA's cards of 10 GiB and more under Windows: of four
//! measured two gain 5 to 9 %, one nothing to 10, and the one of 8 GB nothing, for three times the time in the calls that hand work over; `LEONIDA_NATIVE_ASYNC_KEPT=1` asks for it on any other, `=0` leaves it out.
//!
//! Each recording thread has two contexts, one for each queue, and a context that records follows the textures' states in a track of its own: a
//! texture's record has twelve. The render thread's two and ten are all the build needs for its five threads. But a track says nothing once a job is
//! done: what is in it counts only as long as the context's number is the one it was written with. So the ten are lent job by job, one to each and two
//! to the few that may record for the compute queue, which are lent one of five contexts for it as well. In all others the thread has a context of its
//! own without a track, for the title says with it that the phase has nothing for the queue: whatever is behind that phase waits until it was said.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::threads::BUILT;

/// The call that makes a recording thread's second context, and what it calls.
const MAKE: (usize, [u8; 5]) = (0x43C_39A3, [0xE8, 0x38, 0x50, 0x55, 0x01]);
/// The call in a recording thread's loop that runs one task: (task, first context, second).
const RUN: (usize, [u8; 5]) = (0x43C_430F, [0xE8, 0x5C, 0, 0, 0]);
/// A context's track, a number of 0 to 11, and its place among the compute queue's; and the bits of those nobody has.
const TRACK: usize = 0x12190;
const PLACE: usize = 0x12300;
/// The number a context writes beside what it says in its track; the title adds one when a job begins.
const NUMBER: usize = 0x12194;
const FREE_TRACKS: usize = 0x75E_7EB8;
const FREE_PLACES: usize = 0x75E_7C15;
/// "Does this kind of work go to the compute queue?"
const ASKS: usize = 0x522_DDA0;
/// In a context: the other context of its thread. What hands one to its queue hands that one over too, so a lent one is tied to its borrower's.
const OTHER: usize = 0x12188;
/// The tracks there are, less the render thread's two.
pub(super) const TRACKS: usize = 10;

/// Whether the contexts are lent: asked for, and all of it is in place. Does not change once title code runs.
static ON: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicUsize = AtomicUsize::new(0);
static ASK: AtomicUsize = AtomicUsize::new(0);
/// How many tracks there are beside one for each thread.
static SPARE: AtomicUsize = AtomicUsize::new(0);
/// What nobody has now.
struct Pool {
    contexts: Vec<usize>,
    tracks: Vec<i32>,
    /// The number of the job that is next.
    turn: u64,
}
static POOL: (Mutex<Pool>, Condvar) = (Mutex::new(Pool { contexts: Vec::new(), tracks: Vec::new(), turn: 0 }), Condvar::new());
/// The number the next job gets: they are served in the order the threads took them in, for a job waits for earlier ones only.
static NEXT: AtomicU64 = AtomicU64::new(0);
/// The next number for a context: none has one that any had before.
static NUMBERS: AtomicU32 = AtomicU32::new(0x1000);
/// By track, the title keeps what it once made for the context that had it (the object that records for it, which holds the context) and what ends that.
/// So these go where the context goes.
const MADE_FOR: [usize; 2] = [0x75E_7EC0, 0x75E_7F20];
static KEEPS: Mutex<BTreeMap<usize, [usize; 2]>> = Mutex::new(BTreeMap::new());
/// The jobs for the compute queue that may be ahead of their turn at once: with the others that may, they leave tracks for those that keep it.
pub(super) const MOST_AHEAD: usize = 2;
/// How many jobs for the compute queue, not done yet, went ahead of their turn.
static AHEAD: AtomicUsize = AtomicUsize::new(0);
/// The kinds that in none of very many runs asked whether the queue is on. All others are lent a context, also those that asked and recorded nothing
/// for it, and those nobody has seen yet: a phase that records for the queue in a context without a track ends the title (the first of a storm did, 41).
const NEVER: [u32; 38] = [
    3, 4, 6, 7, 8, 13, 15, 16, 18, 19, 24, 25, 26, 30, 32, 33, 40, 42, 45, 46, 47, 48, 65, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 79, 80, 81, 127,
];

thread_local! {
    /// The kind of phase this thread records now, and whether it has a second context.
    static NOW: Cell<(u32, bool)> = const { Cell::new((u32::MAX, true)) };
    /// The number of the job this thread just took, and whether it went ahead.
    static TOOK: Cell<Option<(u64, bool)>> = const { Cell::new(None) };
}

/// What the player says goes first; else by the kind of card, as whoever starts the game says it, and its `memory` in bytes (0: not known).
fn by_itself(says: Option<&str>, card: Option<&str>, memory: u64, wine: bool) -> bool {
    match says.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => !wine && !(1..10 << 30).contains(&memory) && card.is_some_and(|card| card.starts_with("nvidia")),
    }
}

/// Whether the added threads are to leave the queue on.
pub(super) fn wanted() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let of = |name| std::env::var(name).ok();
        // (Asked before there is a device.)
        let memory = of(leonida_native_menu::does::CARD_BYTES).and_then(|bytes| bytes.trim().parse().ok()).unwrap_or(0);
        by_itself(of("LEONIDA_NATIVE_ASYNC_KEPT").as_deref(), of(leonida_native_menu::does::CARD).as_deref(), memory, crate::panels::on_wine())
    })
}

/// Whether this kind of phase is lent a context for the compute queue.
fn needs(kind: u32) -> bool {
    !NEVER.contains(&kind)
}

/// Whether this kind had not been said in `seen`, a bit each.
fn first_time(seen: &[AtomicU64; 2], kind: u32) -> bool {
    seen.get(kind as usize / 64).is_some_and(|n| n.fetch_or(1 << (kind % 64), Ordering::Relaxed) >> (kind % 64) & 1 == 0)
}

/// What the call of five bytes `at` names.
fn callee(at: (usize, [u8; 5])) -> usize {
    (BASE.load(Ordering::Relaxed) + at.0 + 5).wrapping_add_signed(i32::from_le_bytes([at.1[1], at.1[2], at.1[3], at.1[4]]) as isize)
}

extern "system" fn make(what: usize) -> usize {
    // SAFETY: what the title's call named.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(callee(MAKE)) };
    // (Not all of it was placed: the title keeps its own threads, with what is theirs.)
    if !ON.load(Ordering::Relaxed) {
        return original(what);
    }
    let nth = MADE.fetch_add(1, Ordering::Relaxed);
    if nth == TRACKS - SPARE.load(Ordering::Relaxed) {
        // (Not seen so far: what is lent would still be the contexts of the threads before.)
        tracing::warn!("async compute: the title makes its recording threads anew, and the contexts to lend are those of the ones before");
    }
    let pool = || POOL.0.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: what it is made of has the thread's first context at 8; the title takes and gives these bits with atomic instructions as well.
    let track = |context: usize| unsafe { ((context + TRACK) as *mut i32).replace(-1) };
    let give = |track: i32| {
        if let Ok(track @ 0..=15) = u16::try_from(track) {
            // SAFETY: as above.
            unsafe { (*((BASE.load(Ordering::Relaxed) + FREE_TRACKS) as *const AtomicU16)).fetch_or(1 << track, Ordering::AcqRel) };
        }
    };
    let first = track(unsafe { *((what + 8) as *const usize) });
    if first < 0 {
        return 0;
    }
    pool().tracks.push(first);
    if nth < BUILT {
        let lent = original(what);
        if lent == 0 {
            return 0;
        }
        // SAFETY: a context just made.
        let place = unsafe { ((lent + PLACE) as *const u8).read() };
        let its = track(lent);
        let spare = nth < SPARE.load(Ordering::Relaxed);
        if spare && its >= 0 { pool().tracks.push(its) } else { give(its) }
        tracing::debug!("async compute: context {nth} to lend has place {place}; tracks to lend: {:?}", pool().tracks);
        pool().contexts.push(lent);
    }
    let own = original(what);
    if own != 0 {
        give(track(own));
        // SAFETY: a context just made, nobody has it yet.
        unsafe {
            if let Some(place @ 0..=7) = ((own + PLACE) as *const u8).read().checked_sub(5) {
                (*((BASE.load(Ordering::Relaxed) + FREE_PLACES) as *const AtomicU8)).fetch_or(1 << place, Ordering::AcqRel);
            }
        }
    }
    own
}

/// Whether a job of this kind may go ahead of its turn now: see [`AHEAD`].
pub(super) fn may_go_ahead(kind: u32) -> bool {
    !ON.load(Ordering::Relaxed) || !needs(kind) || AHEAD.load(Ordering::Relaxed) < MOST_AHEAD
}

/// This thread took a job of this kind out of the ring, which it still has locked.
pub(super) fn taken(kind: u32, ahead: bool) {
    let number = ON.load(Ordering::Relaxed).then(|| {
        let ahead = ahead && needs(kind);
        AHEAD.fetch_add(usize::from(ahead), Ordering::Relaxed);
        (NEXT.fetch_add(1, Ordering::Relaxed), ahead)
    });
    TOOK.set(number);
}

/// Waits for the turn of the job `number`, of this kind, and gives it a track, and with `wants` a context and a track for that. A wait that is as long as
/// none should be is told of once: where it stands says why a game stands still.
fn lend(number: Option<u64>, kind: u32, wants: bool) -> (i32, usize, i32) {
    let mut said = false;
    let mut pool = POOL.0.lock().unwrap_or_else(|e| e.into_inner());
    while number.is_some_and(|n| n != pool.turn) || pool.tracks.len() < 1 + usize::from(wants) || (wants && pool.contexts.is_empty()) {
        let (now, waited) = POOL.1.wait_timeout(pool, Duration::from_secs(2)).unwrap_or_else(|e| e.into_inner());
        pool = now;
        if waited.timed_out() && !std::mem::replace(&mut said, true) {
            let (turn, tracks, contexts) = (pool.turn, pool.tracks.len(), pool.contexts.len());
            tracing::warn!(
                "async compute: job {number:?} of phase {kind} waits for more than 2 s, with a context: {wants}. It is the turn of {turn}; there are {tracks} tracks and \
                 {contexts} contexts, and {} jobs went ahead",
                AHEAD.load(Ordering::Relaxed)
            );
        }
    }
    pool.turn += u64::from(number.is_some());
    let first = pool.tracks.pop().unwrap_or(-1);
    let (context, second) = if wants { (pool.contexts.pop().unwrap_or(0), pool.tracks.pop().unwrap_or(-1)) } else { (0, -1) };
    drop(pool);
    POOL.1.notify_all();
    (first, context, second)
}

/// Gives back what [`lend`] gave.
fn give_back((first, context, second): (i32, usize, i32)) {
    let mut pool = POOL.0.lock().unwrap_or_else(|e| e.into_inner());
    pool.tracks.extend([first, second].into_iter().filter(|&t| t >= 0));
    pool.contexts.extend((context != 0).then_some(context));
    drop(pool);
    POOL.1.notify_all();
}

/// Gives `context` this track, and a number nothing in it was written with (the title adds one to it).
///
/// # Safety
/// As [`tie`].
unsafe fn follow(context: usize, track: i32) {
    let made = KEEPS.lock().unwrap_or_else(|e| e.into_inner()).get(&context).copied().unwrap_or_default();
    unsafe {
        swap_made(track, made);
        ((context + TRACK) as *mut i32).write_volatile(track);
        ((context + NUMBER) as *mut u32).write_volatile(NUMBERS.fetch_add(4, Ordering::Relaxed));
    }
}

/// Puts `made` where the title looks for what it made for the context with this track, and says what was there.
///
/// # Safety
/// The track is this thread's now.
unsafe fn swap_made(track: i32, made: [usize; 2]) -> [usize; 2] {
    let Ok(track @ 0..12) = usize::try_from(track) else { return [0; 2] };
    let base = BASE.load(Ordering::Relaxed);
    std::array::from_fn(|i| unsafe { ((base + MADE_FOR[i]) as *mut usize).add(track).replace(made[i]) })
}

/// The track is not this context's any more.
///
/// # Safety
/// As [`follow`].
unsafe fn leave(context: usize, track: i32) {
    let made = unsafe { swap_made(track, [0; 2]) };
    if made != [0; 2] {
        KEEPS.lock().unwrap_or_else(|e| e.into_inner()).insert(context, made);
    }
}

/// Writes which context is the other one of `context`.
///
/// # Safety
/// `context` is one of the title's, and no other thread has it.
unsafe fn tie(context: usize, other: usize) {
    unsafe { ((context + OTHER) as *mut usize).write_volatile(other) };
}

extern "system" fn run(task: usize, first: usize, own: usize) {
    static SEEN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    // SAFETY: what the title's call named, with what it was given or another of the same kind for the second context.
    let original: extern "system" fn(usize, usize, usize) = unsafe { std::mem::transmute(callee(RUN)) };
    if !ON.load(Ordering::Relaxed) {
        return original(task, first, own);
    }
    // SAFETY: a task of the title's: its phase, whose kind is at 0x1C.
    let kind = unsafe { *((*(task as *const usize) + 0x1C) as *const u32) };
    let took = TOOK.take();
    let given = lend(took.map(|t| t.0), kind, needs(kind) && own != 0);
    let lent = given.1 != 0;
    let second = if lent { given.1 } else { own };
    // SAFETY: this thread's own first context, and the one it was just lent: no other thread has them.
    unsafe {
        if first != 0 {
            follow(first, given.0);
        }
        if lent {
            follow(second, given.2);
            if first != 0 {
                tie(first, second);
                tie(second, first);
            }
        }
    }
    NOW.set((kind, lent));
    if first_time(&SEEN, kind) {
        tracing::info!("async compute: phase {kind} begins {} a context for it", if lent { "with" } else { "without" });
    }
    original(task, first, second);
    NOW.set((u32::MAX, true));
    // SAFETY: as before the call.
    unsafe {
        if lent && first != 0 {
            tie(first, own);
            tie(second, 0);
        }
        if first != 0 {
            leave(first, given.0);
        }
        if lent {
            leave(second, given.2);
        }
    }
    give_back(given);
    if took.is_some_and(|t| t.1) {
        AHEAD.fetch_sub(1, Ordering::Relaxed);
    }
}

extern "system" fn asks(mask: u32) -> u32 {
    static SEEN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    let (kind, has) = NOW.get();
    if kind != u32::MAX && !has && first_time(&SEEN, kind) {
        // (What one phase is told all have to be: who waits for the queue's work asks as well as who records it. So it is only said.)
        tracing::warn!("async compute: phase {kind} asks about {mask:#x} without a context for it");
    }
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(u32) -> u32 = unsafe { std::mem::transmute(ASK.load(Ordering::Acquire)) };
    original(mask)
}

/// `threads` is how many there will be; `detour` places a hook at the start of a function of the image.
///
/// # Safety
/// `base` is this exact image, mapped, and no title code has run.
pub(super) unsafe fn place(base: usize, threads: usize, detour: impl Fn(&str, usize, usize, &AtomicUsize) -> Result<(), String>) -> Result<(), String> {
    BASE.store(base, Ordering::Relaxed);
    SPARE.store(TRACKS.saturating_sub(threads), Ordering::Relaxed);
    // SAFETY: by contract; the calls' bytes are compared.
    unsafe {
        leonida_native_loader::call_site(base + MAKE.0, &MAKE.1, make as *const () as usize).map_err(|e| format!("the second context's maker: {e}"))?;
        leonida_native_loader::call_site(base + RUN.0, &RUN.1, run as *const () as usize).map_err(|e| format!("the call that runs a task: {e}"))?;
    }
    detour("what asks for the compute queue", ASKS, asks as *const () as usize, &ASK)?;
    ON.store(true, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::by_itself;

    #[test]
    fn it_is_on_by_itself_with_nvidias_larger_cards_under_windows_alone() {
        const LARGE: u64 = 12 << 30;
        let on = |card| by_itself(None, Some(card), LARGE, false);
        assert_eq!(["nvidia-32", "amd-64-rdna2", "amd-64-later", "intel-16", ""].map(on), [true, false, false, false, false]);
        assert!(!by_itself(None, None, LARGE, false) && !by_itself(None, Some("nvidia-32"), LARGE, true));
        let of = |memory| by_itself(None, Some("nvidia-32"), memory, false);
        assert_eq!([0, 8 << 30, (10 << 30) - 1, 10 << 30].map(of), [true, false, false, true]);
        assert!(by_itself(Some("1"), Some("nvidia-32"), 8 << 30, false), "who asks for it has it");
        assert!(by_itself(Some("1"), Some("amd-64-later"), LARGE, true) && !by_itself(Some(" 0 "), Some("nvidia-32"), LARGE, false));
        assert!(by_itself(Some("yes"), Some("nvidia-32"), LARGE, false), "what is neither says nothing");
    }

    #[test]
    fn jobs_are_served_in_the_order_they_were_taken_in() {
        let order = std::sync::Mutex::new(Vec::new());
        super::give_back((3, 7, 4));
        std::thread::scope(|s| {
            for n in [2, 1, 0] {
                let order = &order;
                s.spawn(move || {
                    // (The middle one records nothing for the compute queue, and still has its turn.)
                    let given = super::lend(Some(n), 41, n != 1);
                    order.lock().unwrap().push((n, given.1, given.2 >= 0));
                    super::give_back(given);
                });
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
        assert_eq!(*order.lock().unwrap(), [(0, 7, true), (1, 0, false), (2, 7, true)]);
    }

    #[test]
    fn a_phase_nobody_has_seen_is_lent_one() {
        assert!(super::needs(41) && super::needs(89) && super::needs(4000));
        assert!(!super::needs(80) && super::needs(90));
    }
}
