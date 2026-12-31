//! More room for the lists of what stands in the world and in its rooms (`LEONIDA_LIST_ROOM`).
//!
//! The title has a list of objects for the world outdoors, for every interior that is there and for each of its rooms, all
//! of them in one pool of 25,000 places of 80 bytes. A list that grows gets its new length while it still has the old one;
//! with too few places free for that the title stops itself (`+0x43585c`, `+0x7627ec`, and `+0x122643f` for a new list).
//! One player's game ended so, at the first. The pool has twice the places now, 1.9 MiB more. That is room, not a cure:
//! what had filled it in that game is not known. What was measured and what was not read: the Native engine's
//! `list_room.rs`, which has the same.
//!
//! The log says how full it was when it was fullest, and what was wanted when there was no room, before the title ends.
//! The first is counted when a list has its new length and has given the old one back: while it grew, both were taken, and
//! that is not in it.
//! Both are read where a list has just asked, on the thread that asked: nothing locks the pool, and its table of free
//! places moves when it grows.
//!
//! On by default. `LEONIDA_LIST_ROOM=0` (or `off`) leaves the title's number, and says none of this.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::time::Duration;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// How often the log says how full the pool was at the most, when that is more than it said last.
const EVERY: Duration = Duration::from_secs(60);

/// Where the title writes how many places the pool has, and asks for that many bytes.
const AT: usize = 0x05AD_7A27;
/// The bytes of one place.
const PLACE: u32 = 0x50;
/// How many places the title makes, and how many there are now.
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
/// `pool` is the title's pool, and this is the thread that has just changed it.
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
/// title stops itself next, so that is an error: the log writes one at once, on the thread that says it.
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

/// How many places the list has.
///
/// # Safety
/// `list` is a list's entry of the title's pool.
unsafe fn length(list: usize) -> u32 {
    // SAFETY: by contract.
    unsafe { ((list + LENGTH) as *const u32).read() }
}

/// In place of the title's call: `list` gets `more` places.
extern "system" fn grows(pool: usize, list: usize, more: u32) -> u32 {
    // SAFETY: the function the call was to, and its arguments, of which it reads the length itself.
    let (own, has) = unsafe { (std::mem::transmute::<usize, extern "system" fn(usize, usize, u32) -> u32>(BASE.load(Acquire) + GROWS.1), length(list)) };
    let answer = own(pool, list, more);
    // SAFETY: the pool the title has just changed, on this thread.
    unsafe { asked(pool, has, has.saturating_add(more), answer != NO_ROOM, &FULLEST) };
    answer
}

/// In place of the title's call: `list` gets `places` in all, more or fewer than it has. (With none its entry is gone.)
extern "system" fn sets(pool: usize, list: usize, places: u32) -> u32 {
    // SAFETY: as in `grows`.
    let (own, has) = unsafe { (std::mem::transmute::<usize, extern "system" fn(usize, usize, u32) -> u32>(BASE.load(Acquire) + SETS.1), length(list)) };
    let answer = own(pool, list, places);
    // SAFETY: as in `grows`.
    unsafe { asked(pool, has, places, answer != NO_ROOM, &FULLEST) };
    answer
}

/// In place of the title's call: a new list of `places`, for `owner`. Its answer is the list's entry, none without room.
extern "system" fn begins(pool: usize, places: u32, owner: usize) -> usize {
    // SAFETY: the function the call was to.
    let own = unsafe { std::mem::transmute::<usize, extern "system" fn(usize, u32, usize) -> usize>(BASE.load(Acquire) + BEGINS.1) };
    let entry = own(pool, places, owner);
    // SAFETY: as in `grows`.
    unsafe { asked(pool, 0, places, entry != 0, &FULLEST) };
    entry
}

/// `mov dword ptr [rcx], places; mov rsi, rcx; mov edx, bytes`: how many places there are, and the bytes asked for them. The second is made of the
/// first: with more places than bytes the title would write behind its memory.
const fn makes(places: u32) -> [u8; 14] {
    let ([a, b, c, d], [e, f, g, h]) = (places.to_le_bytes(), (places * PLACE).to_le_bytes());
    [0xC7, 0x01, a, b, c, d, 0x48, 0x89, 0xCE, 0xBA, e, f, g, h]
}

/// The call at `site` of `function`.
const fn call((site, function): (usize, usize)) -> [u8; 5] {
    let [a, b, c, d] = (function.wrapping_sub(site + 5) as u32).to_le_bytes();
    [0xE8, a, b, c, d]
}

/// Says how full the pool was at the most, whenever that is more than it was. (On a thread of its own: the log's other end
/// can keep whoever writes to it waiting.)
fn watch() {
    let mut said = 0;
    loop {
        std::thread::sleep(EVERY);
        let most = FULLEST.load(Relaxed);
        if most > said {
            said = most;
            if let Some(filled) = Filled::kept(most) {
                tracing::info!("{}", filled.line());
            }
        }
    }
}

/// Has the title of build `blake3_hex` at `base` make the larger pool, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LIST_ROOM") {
        tracing::info!("the lists of what stands in the world: the title's room for them (LEONIDA_LIST_ROOM)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`, and no title code runs yet. Three whole instructions, compared.
    match unsafe { leonida_loader::patch(base + AT, &makes(THEIRS), &makes(PLACES)) } {
        Ok(()) => tracing::debug!(PLACES, "the lists of what stands in the world: more room"),
        Err(e) => tracing::warn!("the lists of what stands in the world: the title's room for them: {e}"),
    }
    BASE.store(base, Release);
    let mut placed = false;
    for (site, ours) in [(GROWS, grows as *const () as usize), (SETS, sets as *const () as usize), (BEGINS, begins as *const () as usize)] {
        // SAFETY: as above; the call is compared, and ours has the signature of the function it was to. (Without it only the lines are missing.)
        match unsafe { leonida_loader::call_site(base + site.0, &call(site), ours) } {
            Ok(()) => placed = true,
            Err(e) => tracing::warn!("the lists of what stands in the world: how full they are is not said: {e}"),
        }
    }
    if placed && let Err(e) = std::thread::Builder::new().name("list room".into()).spawn(watch) {
        tracing::warn!("the lists of what stands in the world: how full they are is said only when there is no room: {e}");
    }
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
    fn the_title_makes_twenty_five_thousand_and_asks_at_these_calls() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let is = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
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
        // SAFETY: a pool of ours, laid out as the title's.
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
            // An error, not less: whatever is less the log writes later, and the title ends before.
            assert_eq!(*level, tracing::Level::ERROR);
            assert!(text.contains(numbers), "{text}");
        }
    }
}
