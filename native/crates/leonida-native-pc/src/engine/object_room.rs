//! More room for objects of the world that are there in full.
//!
//! What stands around in the world far away is a short entry only. Coming nearer it is made in full, in a pool of 1,500 the engine sets up once at the
//! start. Nobody asks whether a place is free: with none left the engine stops itself, at +0x515566b. A player's game ended so again and again near one
//! place of the map (1,500 of 1,500 in use), with more traffic and a longer draw distance than the engine's own. Why it fills there is not known.
//!
//! The pool has twice the places now. Whoever goes over it reads from the pool itself how many there are, and what the engine keeps beside it for each
//! place is made after that number, too. It takes 2.7 MiB more. The log says how many are in use, so that one can tell a crowd from a leak.
//!
//! A second pool ends the same way, at +0x3e425da: 40,000 entries of 16 bytes, one for each thing the engine has by its name while something names it.
//! Three players' games ended there with 40,000 of 40,000 in use, two of them with details drawn four times as far and more (of the third it is
//! not known). It has 60,000 now (0.3 MiB more); the table beside it is made after the pool's own number. Places have 16 bits.
//!
//! A third one, at +0xb03e31: entries of 3,984 bytes, one for each vehicle and each of the people that is there in full. Five reports of version 2.2.6 end
//! there (and one of the usual engine), one 20 seconds after the game's start; since that version the engine's tables of people have more places
//! (`crowd_room.rs` in `apps/leonida/src`), and before it no report did. The engine has 550 on both consoles; at most 380 were seen in use, while a world loads, and they go again. It has 1,100 places now (2.1 MiB more). More than
//! 1,000 can never be wanted: there is room for 700 vehicles, and 300 people have a place in the table such an entry comes with. A log with more in use
//! than that says that entries are lost. What the engine keeps beside it grows with the number in use; its number is handed on in 16 bits.
//!
//! A fourth is only looked at, nothing about it is changed: 55,000 entries of 192 bytes, most of the engine's models. The engine ends itself with none left
//! (+0x5248f91, and there as well with none left in one of two small pools of other models: `crowd_room.rs` looks at all there are). Another port tells of a
//! player's game (16 GB of memory, a card with 8) that ended there after an hour and 24 minutes; no report of ours is known to. The log says how many are in
//! use and the most there were, and the same of the table in which each model has a place. In 70 minutes in 25 places it was at most 45,044 here and 48,969
//! of 60,000 there, and in 13 players' games of 2.2.7 at most 51,409 and 55,336: more places here would need as many more there. (origin: NOTICE.md)
//!
//! `LEONIDA_NATIVE_OBJECT_ROOM=0`: the engine's own numbers. (The third pool's own only with `LEONIDA_CROWD_ROOM=0` too, for `crowd_room.rs` says 1,100
//! as well where it is asked.)

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

/// Where the engine asks its list of pools how many places this one has.
const AT: usize = 0x05BB_10E0;
const ASKS: [u8; 5] = [0xE8, 0x5B, 0xDE, 0x51, 0xFF]; // call +0x50cef40
/// How many there are now. (A handle has 17 bits for the place.)
const PLACES: u32 = 3000;

/// Where the engine asks for the second pool's, and how many there are now.
const NAMED_AT: usize = 0x05DC_1020;
const NAMED_ASKS: [u8; 5] = [0xE8, 0x1B, 0xDF, 0x30, 0xFF]; // call +0x50cef40
const NAMED_PLACES: u32 = 60_000;

/// Where the engine asks for the third pool's, and how many there are now.
const LARGE_AT: usize = 0x05D3_F7E7;
const LARGE_ASKS: [u8; 5] = [0xE8, 0x54, 0xF7, 0x38, 0xFF]; // call +0x50cef40
const LARGE_PLACES: u32 = 1_100;

/// Where the engine has the pools' addresses, and in a pool: how many places there are, and how many are in use.
const POOL: usize = 0x098F_1478;
const NAMED_POOL: usize = 0x098D_26A0;
const LARGE_POOL: usize = 0x0800_A290;
const TASKS_POOL: usize = 0x098F_14D0;
/// Of the table in which each of the engine's models has a place, those of the fourth pool as well: how many it has, and behind that how many are taken.
const TASKS_TABLE: usize = 0x076D_5CA4;
const COUNT: usize = 0xC;
const USED: usize = 0x10;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The most in use at the start of a frame since the last line, and in all.
static MOST: AtomicU32 = AtomicU32::new(0);
static EVER: AtomicU32 = AtomicU32::new(0);
/// Of the second pool, in all.
static NAMED_EVER: AtomicU32 = AtomicU32::new(0);
/// Of the third: in use at the start of the last frame, how many places there are, and the most in use in all. (The engine gives this one back when
/// a session ends, on the thread that begins its frames: only that one looks into it.)
static LARGE: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
/// The same of the fourth, which the engine gives back at its end, and of its table.
static TASKS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static TABLE: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// How many places are in use in the pool whose address is at `pool`, and how many there are; none before the engine has made it.
///
/// # Safety
/// `base` is where the program of this build is mapped.
unsafe fn used(base: usize, pool: usize) -> Option<(u32, u32)> {
    // SAFETY: by contract; the engine sets the address once the pool is made, and keeps the pool to its end.
    unsafe {
        let pool = (*((base + pool) as *const AtomicUsize)).load(Relaxed);
        let at = |field: usize| (*((pool + field) as *const AtomicU32)).load(Relaxed);
        (pool != 0).then(|| (at(USED), at(COUNT)))
    }
}

/// Once a frame.
pub(super) fn look() {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return;
    }
    // SAFETY: the base `install` was given.
    if let Some((used, _)) = unsafe { used(base, POOL) } {
        MOST.fetch_max(used, Relaxed);
        EVER.fetch_max(used, Relaxed);
    }
    // SAFETY: as above.
    if let Some((used, _)) = unsafe { used(base, NAMED_POOL) } {
        NAMED_EVER.fetch_max(used, Relaxed);
    }
    for (seen, pool) in [(&LARGE, LARGE_POOL), (&TASKS, TASKS_POOL)] {
        // SAFETY: as above.
        if let Some((used, of)) = unsafe { used(base, pool) } {
            note(seen, used, of);
        }
    }
    // SAFETY: two numbers of the engine's data, on their four bytes, which stay for as long as it runs.
    let [of, used] = [0, 4].map(|at| unsafe { AtomicU32::from_ptr((base + TASKS_TABLE + at) as *mut u32) }.load(Relaxed));
    note(&TABLE, used, of);
}

fn note(seen: &[AtomicU32; 3], used: u32, of: u32) {
    seen[0].store(used, Relaxed);
    seen[1].store(of, Relaxed);
    seen[2].fetch_max(used, Relaxed);
}

/// What the log says of a pool [`look`] looked into; nothing before that.
fn seen(what: &str, of: &[AtomicU32; 3]) -> String {
    let [now, places, ever] = of.each_ref().map(|n| n.load(Relaxed));
    if places == 0 { String::new() } else { format!("; {what}: {now} of {places}, at most {ever}") }
}

/// How full the pools are, for the log.
pub(crate) fn line() -> Option<String> {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return None;
    }
    // SAFETY: the base `install` was given.
    let (now, of) = unsafe { used(base, POOL) }?;
    let most = MOST.swap(0, Relaxed).max(now);
    // SAFETY: as above.
    let named = unsafe { used(base, NAMED_POOL) }.map_or_else(String::new, |(now, of)| format!("; things by name: {now} of {of}, at most {}", NAMED_EVER.load(Relaxed).max(now)));
    let (large, tasks) = (seen("entries of 3,984 bytes", &LARGE), seen("models of 192 bytes", &TASKS) + &seen("the table of all models", &TABLE));
    Some(format!("the world's objects there in full: {now} of {of}, at most {most} since the last line and {} in all{named}{large}{tasks}", EVER.load(Relaxed).max(most)))
}

/// The answer instead of the question.
const fn says(places: u32) -> [u8; 5] {
    let n = places.to_le_bytes();
    [0xB8, n[0], n[1], n[2], n[3]] // mov eax, places
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if !super::enabled("LEONIDA_NATIVE_OBJECT_ROOM") {
        tracing::info!("the engine: its own room for objects and for things by name (LEONIDA_NATIVE_OBJECT_ROOM=0)");
        return Ok(());
    }
    // SAFETY: by contract; the bytes are compared.
    unsafe { super::mend(base, AT, &ASKS, &says(PLACES), "room for the world's objects") }?;
    // SAFETY: as above.
    unsafe { super::mend(base, NAMED_AT, &NAMED_ASKS, &says(NAMED_PLACES), "room for things by name") }?;
    // SAFETY: as above.
    unsafe { super::mend(base, LARGE_AT, &LARGE_ASKS, &says(LARGE_PLACES), "room for the entries of 3,984 bytes") }?;
    BASE.store(base, Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pool_is_told_its_places() {
        assert_eq!(super::says(super::PLACES), [0xB8, 0xB8, 0x0B, 0, 0]);
        // (The last handle's place, 0x1ffff, means none, and the one before it ends the list of free ones.)
        const { assert!(super::PLACES > 1500 && super::PLACES < 0x1_FFFE) };
        // The call the bytes make goes to the engine's look into its list.
        let by = i32::from_le_bytes(super::ASKS[1..].try_into().unwrap());
        assert_eq!((super::AT + 5).wrapping_add_signed(by as isize), 0x050C_EF40);
        // The second pool's: 0xfffe ends the list of its free places.
        assert_eq!(super::says(super::NAMED_PLACES), [0xB8, 0x60, 0xEA, 0, 0]);
        const { assert!(super::NAMED_PLACES > 40_000 && super::NAMED_PLACES < 0xFFFE) };
        let by = i32::from_le_bytes(super::NAMED_ASKS[1..].try_into().unwrap());
        assert_eq!((super::NAMED_AT + 5).wrapping_add_signed(by as isize), 0x050C_EF40);
        // The third's: its number is handed on in 16 bits.
        const { assert!(super::LARGE_PLACES > 700 + 300 && super::LARGE_PLACES < 0xFFFF) };
        let by = i32::from_le_bytes(super::LARGE_ASKS[1..].try_into().unwrap());
        assert_eq!((super::LARGE_AT + 5).wrapping_add_signed(by as isize), 0x050C_EF40);
    }

    #[test]
    fn the_log_says_how_full_a_pool_is_once_it_is_there() {
        use std::sync::atomic::AtomicU32;
        let pool = [0, 0, 0].map(AtomicU32::new);
        assert_eq!(super::seen("a pool", &pool), "");
        super::note(&pool, 90, 55_000);
        super::note(&pool, 7, 55_000);
        assert_eq!(super::seen("a pool", &pool), "; a pool: 7 of 55000, at most 90");
    }

    #[test]
    fn the_places_in_use_are_read_from_the_pool() {
        let pool = [0u32, 0, 0x730, 3000, 1234, 0];
        let mut address = 0usize;
        // SAFETY: a base from which the engine's place for the address is the variable above.
        let used = |address: &usize| unsafe { super::used((address as *const usize as usize).wrapping_sub(super::POOL), super::POOL) };
        assert_eq!(used(&address), None);
        address = pool.as_ptr() as usize;
        assert_eq!(used(&address), Some((1234, 3000)));
    }
}
