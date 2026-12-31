//! More room for the lists of what stands in the world and in its rooms.
//!
//! The engine has a list of objects for the world outdoors, for every interior that is there and for each of its rooms. All of them lie in one pool of
//! 25,000 places of 80 bytes, made once at the start. A list that grows gets its new length while it still has the old one. With too few places free for
//! that the engine stops itself: at +0x43585c, where it has pushed all free places together before; at +0x7627ec, where a list is given a length of its
//! own and it has not; at +0x122643f for a new list. One player's game ended at the first.
//!
//! The pool has twice the places now, 1.9 MiB more. That is room, not a cure: what had filled it in that game is not known. A fast drive through the
//! city, made twice in one game and looked at once a second, took 11,467 and 11,450 places at the most, near the same place of the map, and gave them
//! back. A place in the pool has 32 bits wherever the pool's own functions have one, and the 16 bits of an object's place count within its list, which
//! the pool's size does not change. Who else is handed such a place was not followed to the end.
//!
//! The log says how full it was when it was fullest, and what was wanted when there was no room, before the engine ends. The first is counted when a list
//! has its new length and has given the old one back: while it grew, both were taken, and that is not in it. Both are read where a list has just asked,
//! on the thread that asked: nothing locks the pool, and its table of free places moves when it grows.
//! `LEONIDA_NATIVE_LIST_ROOM=0`: the engine's own number, and none of these lines.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

/// Where the engine writes how many places the pool has, and asks for that many bytes.
const AT: usize = 0x05AD_7A27;
/// The bytes of one place.
const PLACE: u32 = 0x50;
/// How many places the engine makes, and how many there are now.
const THEIRS: u32 = 25_000;
const PLACES: u32 = 50_000;

/// A list that grows, one that is given another length, and a new one: the call of it, and the function called.
const GROWS: (usize, usize) = (0x0043_5845, 0x0043_5860);
const SETS: (usize, usize) = (0x0076_27D5, 0x053B_9580);
const BEGINS: (usize, usize) = (0x0122_6432, 0x01F6_F000);
/// The answer of the first two when there is no room.
const NO_ROOM: u32 = 1;

/// In the pool: how many places there are, the table of the free ones (where a stretch begins, and how long it is) and how many stretches it has.
const COUNT: usize = 0;
const FREE: usize = 0x10;
const STRETCHES: usize = 0x18;
/// In a list's entry of the pool: how many places it has.
const LENGTH: usize = 0x14;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// [`Filled`] when the pool was fullest: what was taken in the upper half, what was free in the lower.
static FULLEST: AtomicU64 = AtomicU64::new(0);

/// How many places of the pool are taken, and how many are free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Filled {
    taken: u32,
    free: u32,
}

/// How long each stretch of free places is.
///
/// # Safety
/// `pool` is the engine's pool, and this is the thread that has just changed it.
unsafe fn free(pool: usize) -> impl Iterator<Item = u32> {
    // SAFETY: by contract.
    let (table, stretches) = unsafe { (((pool + FREE) as *const *const [u32; 2]).read(), ((pool + STRETCHES) as *const u16).read()) };
    // SAFETY: the table has as many stretches as the pool says.
    (0..usize::from(stretches)).map(move |i| unsafe { (*table.add(i))[1] })
}

impl Filled {
    /// # Safety
    /// As [`free`].
    unsafe fn of(pool: usize) -> Filled {
        // SAFETY: by contract.
        let (count, free) = unsafe { (((pool + COUNT) as *const u32).read(), free(pool).fold(0, u32::saturating_add)) };
        Filled { taken: count.saturating_sub(free), free }
    }

    /// Keeps it in `fullest`, if it is fuller than what is there.
    fn keep(self, fullest: &AtomicU64) {
        fullest.fetch_max(u64::from(self.taken) << 32 | u64::from(self.free), Relaxed);
    }

    /// What [`Filled::keep`] has kept as `both`. None before the first list.
    fn kept(both: u64) -> Option<Filled> {
        (both != 0).then_some(Filled { taken: (both >> 32) as u32, free: both as u32 })
    }

    fn places(self) -> u32 {
        self.taken.saturating_add(self.free)
    }

    fn line(self) -> String {
        format!("the lists of what stands in the world and in its rooms: at most {} of {} places taken so far, {} free then", self.taken, self.places(), self.free)
    }
}

/// What a list has just asked for on this thread is kept in `fullest`; without `room` it is said: a list of `has` places (0: a new one) wanted `wants`. The
/// engine stops itself next, so that is an error: the log writes one at once, on the thread that says it.
///
/// # Safety
/// As [`free`].
unsafe fn asked(pool: usize, has: u32, wants: u32, room: bool, fullest: &AtomicU64) {
    // SAFETY: by contract.
    let filled = unsafe { Filled::of(pool) };
    filled.keep(fullest);
    if !room {
        // SAFETY: by contract.
        let longest = unsafe { free(pool) }.max().unwrap_or(0);
        tracing::error!(
            "the lists of what stands in the world and in its rooms: no room. A list of {has} places wants {wants}; {} of {} are taken, {} free, {longest} of them in one stretch. The game stops itself here",
            filled.taken,
            filled.places(),
            filled.free
        );
    }
}

/// How full the pool was when it was fullest, for the log.
pub(crate) fn line() -> Option<String> {
    Filled::kept(FULLEST.load(Relaxed)).map(Filled::line)
}

/// How many places the list has.
///
/// # Safety
/// `list` is a list's entry of the engine's pool.
unsafe fn length(list: usize) -> u32 {
    // SAFETY: by contract.
    unsafe { ((list + LENGTH) as *const u32).read() }
}

/// In place of the engine's call: `list` gets `more` places.
extern "system" fn grows(pool: usize, list: usize, more: u32) -> u32 {
    // SAFETY: the function the call was to, and its arguments, of which it reads the length itself.
    let (own, has) = unsafe { (std::mem::transmute::<usize, extern "system" fn(usize, usize, u32) -> u32>(BASE.load(Acquire) + GROWS.1), length(list)) };
    let answer = own(pool, list, more);
    // SAFETY: the pool the engine has just changed, on this thread.
    unsafe { asked(pool, has, has.saturating_add(more), answer != NO_ROOM, &FULLEST) };
    answer
}

/// In place of the engine's call: `list` gets `places` in all, more or fewer than it has. (With none its entry is gone.)
extern "system" fn sets(pool: usize, list: usize, places: u32) -> u32 {
    // SAFETY: as in `grows`.
    let (own, has) = unsafe { (std::mem::transmute::<usize, extern "system" fn(usize, usize, u32) -> u32>(BASE.load(Acquire) + SETS.1), length(list)) };
    let answer = own(pool, list, places);
    // SAFETY: as in `grows`.
    unsafe { asked(pool, has, places, answer != NO_ROOM, &FULLEST) };
    answer
}

/// In place of the engine's call: a new list of `places`, for `owner`. Its answer is the list's entry, none without room.
extern "system" fn begins(pool: usize, places: u32, owner: usize) -> usize {
    // SAFETY: the function the call was to.
    let own = unsafe { std::mem::transmute::<usize, extern "system" fn(usize, u32, usize) -> usize>(BASE.load(Acquire) + BEGINS.1) };
    let entry = own(pool, places, owner);
    // SAFETY: as in `grows`.
    unsafe { asked(pool, 0, places, entry != 0, &FULLEST) };
    entry
}

/// `mov dword ptr [rcx], places; mov rsi, rcx; mov edx, bytes`: how many places there are, and the bytes asked for them. The second is made of the
/// first: with more places than bytes the engine would write behind its memory.
const fn makes(places: u32) -> [u8; 14] {
    let ([a, b, c, d], [e, f, g, h]) = (places.to_le_bytes(), (places * PLACE).to_le_bytes());
    [0xC7, 0x01, a, b, c, d, 0x48, 0x89, 0xCE, 0xBA, e, f, g, h]
}

/// The call at `site` of `function`.
const fn call((site, function): (usize, usize)) -> [u8; 5] {
    let [a, b, c, d] = (function.wrapping_sub(site + 5) as u32).to_le_bytes();
    [0xE8, a, b, c, d]
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if !super::enabled("LEONIDA_NATIVE_LIST_ROOM") {
        tracing::info!("the engine: its own room for the lists of what stands in the world (LEONIDA_NATIVE_LIST_ROOM=0)");
        return Ok(());
    }
    // SAFETY: by contract; the bytes are compared.
    unsafe { super::mend(base, AT, &makes(THEIRS), &makes(PLACES), "room for the lists of what stands in the world") }?;
    BASE.store(base, Release);
    for (site, ours) in [(GROWS, grows as *const () as usize), (SETS, sets as *const () as usize), (BEGINS, begins as *const () as usize)] {
        // SAFETY: by contract; the call is compared, and ours has the signature of the function it was to. (Without it only the lines are missing.)
        if let Err(e) = unsafe { leonida_native_loader::call_site(base + site.0, &call(site), ours) } {
            tracing::warn!("the engine: how full the lists of what stands in the world are is not said: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Keeps what is said, and how.
    struct Heard(Mutex<Vec<(tracing::Level, String)>>);

    impl tracing::Subscriber for Heard {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Text(String);
            impl tracing::field::Visit for Text {
                fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                    self.0 += &format!("{value:?}");
                }
            }
            let mut text = Text(String::new());
            event.record(&mut text);
            self.0.lock().unwrap().push((*event.metadata().level(), text.0));
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// What `run` says.
    fn heard(run: impl FnOnce()) -> Vec<(tracing::Level, String)> {
        let heard = std::sync::Arc::new(Heard(Mutex::default()));
        tracing::subscriber::with_default(heard.clone(), run);
        std::mem::take(&mut *heard.0.lock().unwrap())
    }

    #[test]
    fn the_places_and_their_bytes_change_together() {
        let number = |code: &[u8; 14], at: usize| u32::from_le_bytes(code[at..at + 4].try_into().unwrap());
        for (code, places, bytes) in [(makes(THEIRS), 25_000, 2_000_000), (makes(PLACES), 50_000, 4_000_000)] {
            assert_eq!((number(&code, 2), number(&code, 10)), (places, bytes));
            assert_eq!((&code[..2], &code[6..10]), (&[0xC7, 0x01][..], &[0x48, 0x89, 0xCE, 0xBA][..]));
        }
        // (An object's place in its list has 16 bits, and so has a list's length where its owner keeps it.)
        const { assert!(PLACES <= 0xFFFF) };
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_engine_makes_twenty_five_thousand_and_asks_at_these_calls() {
        let Some(file) = crate::engine::mapped::program() else { return };
        let is = |rva: usize, len: usize| crate::engine::mapped::code(&file, rva, len).expect("in the file");
        assert_eq!(is(AT, 14), makes(THEIRS));
        for site in [GROWS, SETS, BEGINS] {
            assert_eq!(is(site.0, 5), call(site), "{:#x}", site.0);
        }
    }

    #[repr(C)]
    struct Pool {
        count: u32,
        places: usize,
        free: *const [u32; 2],
        stretches: u16,
    }

    /// What is kept and said of a list that asks in `pool`.
    fn asks(pool: &Pool, has: u32, wants: u32, room: bool, fullest: &AtomicU64) -> Vec<(tracing::Level, String)> {
        // SAFETY: a pool of ours, laid out as the engine's.
        heard(|| unsafe { asked(std::ptr::from_ref(pool) as usize, has, wants, room, fullest) })
    }

    #[test]
    fn what_is_free_is_the_sum_of_all_stretches_and_the_fullest_moment_is_kept() {
        let (free, fullest) = ([[100, 40], [900, 60], [2000, 5000]], AtomicU64::new(0));
        assert_eq!(Filled::kept(fullest.load(Relaxed)), None);
        for (stretches, taken, most) in [(3, 1900, 1900), (2, 6900, 6900), (3, 1900, 6900)] {
            let pool = Pool { count: 7000, places: 0, free: free.as_ptr(), stretches };
            // SAFETY: as in `asks`.
            assert_eq!(unsafe { Filled::of(&raw const pool as usize) }, Filled { taken, free: 7000 - taken });
            assert!(asks(&pool, 1, 2, true, &fullest).is_empty());
            assert_eq!(Filled::kept(fullest.load(Relaxed)), Some(Filled { taken: most, free: 7000 - most }));
        }
        let line = Filled::kept(fullest.load(Relaxed)).unwrap().line();
        assert!(line.ends_with("at most 6900 of 7000 places taken so far, 100 free then"), "{line}");
    }

    #[test]
    fn a_list_without_room_is_an_error_with_its_numbers() {
        let free = [[100, 40], [900, 60]];
        let some = Pool { count: 25_000, places: 0, free: free.as_ptr(), stretches: 2 };
        // (No stretch: the table need not be there.)
        let none = Pool { count: 25_000, places: 0, free: std::ptr::null(), stretches: 0 };
        for (pool, numbers) in [
            (some, "A list of 7500 places wants 7564; 24900 of 25000 are taken, 100 free, 60 of them in one stretch."),
            (none, "A list of 7500 places wants 7564; 25000 of 25000 are taken, 0 free, 0 of them in one stretch."),
        ] {
            let said = asks(&pool, 7500, 7564, false, &AtomicU64::new(0));
            let [(level, text)] = &said[..] else { panic!("{said:?}") };
            // An error, not less: whatever is less the log writes later, and the engine ends before.
            assert_eq!(*level, tracing::Level::ERROR);
            assert!(text.contains(numbers), "{text}");
        }
    }

    /// The engine's own code makes the pool and its lists, in a copy of the program: what stops it with its own number of places has room with ours.
    #[test]
    #[ignore = "needs the game's executable (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn the_engine_s_own_lists_have_room() {
        static ASKED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
        extern "system" fn gives(align: usize, bytes: usize) -> usize {
            ASKED.lock().unwrap().push((align, bytes));
            Box::leak(vec![0u128; bytes.div_ceil(16).max(1)].into_boxed_slice()).as_mut_ptr() as usize
        }
        extern "system" fn gives_one(bytes: usize) -> usize {
            gives(16, bytes)
        }
        extern "system" fn takes_back(_: usize, _: usize) {}
        extern "system" fn copies(to: *mut u8, from: *const u8, bytes: usize) -> *mut u8 {
            if bytes != 0 {
                // SAFETY: the engine's own request; the two may overlap.
                unsafe { std::ptr::copy(from, to, bytes) };
            }
            to
        }

        let base = crate::engine::mapped::mapped();
        // The engine's memory is not there: ours, in the place of the functions that give it.
        for (rva, ours) in [(0x4D9_C140, gives as *const () as usize), (0x4F9_7130, gives_one as *const () as usize), (0x4D9_C130, takes_back as *const () as usize)] {
            let mut jump = [0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0]; // mov rax, ours; jmp rax
            jump[2..10].copy_from_slice(&ours.to_le_bytes());
            // SAFETY: the copy's code, writable, before any of it runs.
            unsafe { std::ptr::copy_nonoverlapping(jump.as_ptr(), (base + rva) as *mut u8, jump.len()) };
        }
        // No import of the copy is bound: ours for the two its lists use, `memcpy` and `memmove`.
        for slot in [0x679_4358, 0x679_4360] {
            // SAFETY: the copy's table of imports, writable.
            unsafe { ((base + slot) as *mut usize).write(copies as *const () as usize) };
        }
        // SAFETY: the engine's functions in the copy, with their signatures.
        let (make, clear) = unsafe {
            (
                std::mem::transmute::<usize, extern "system" fn(usize) -> usize>(base + 0x5AD_7A20),
                std::mem::transmute::<usize, extern "system" fn(usize)>(base + 0x5AF_B2E0),
            )
        };
        BASE.store(base, Release);
        // The list outdoors, all the rooms behind it; the list outdoors grows, and is given another length.
        let play = || {
            ASKED.lock().unwrap().clear();
            let mut pool = [0u64; 6];
            let at = pool.as_mut_ptr() as usize;
            make(at);
            let asked = ASKED.lock().unwrap()[0];
            clear(at);
            let outdoors = begins(at, 7500, 0);
            assert!(outdoors != 0 && begins(at, 10_000, 0) != 0);
            // SAFETY: the pool above.
            let of = |answer: u32| (answer, unsafe { Filled::of(at) });
            (asked, of(grows(at, outdoors, 64)), of(sets(at, outdoors, 8000)))
        };
        let mut of = None;
        let said = heard(|| of = Some(play()));
        let full = (NO_ROOM, Filled { taken: 17_500, free: 7500 });
        assert_eq!(of, Some(((16, 2_000_000), full, full)));
        let numbers = |wants: u32| format!("A list of 7500 places wants {wants}; 17500 of 25000 are taken, 7500 free, 7500 of them in one stretch.");
        assert!(matches!(&said[..], [(_, first), (_, second)] if first.contains(&numbers(7564)) && second.contains(&numbers(8000))), "{said:?}");

        // SAFETY: the copy, of which nothing runs now.
        unsafe { install(base) }.unwrap();
        let said = heard(|| of = Some(play()));
        assert_eq!(of, Some(((16, 4_000_000), (0, Filled { taken: 17_564, free: 32_436 }), (0, Filled { taken: 18_000, free: 32_000 }))));
        assert!(said.is_empty(), "{said:?}");
        for site in [GROWS, SETS, BEGINS] {
            // SAFETY: the copy's code.
            assert_ne!(unsafe { ((base + site.0) as *const [u8; 5]).read() }, call(site));
        }
    }
}
