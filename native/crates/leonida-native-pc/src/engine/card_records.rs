//! How full the engine's small pools of records for the card get: looked at and said, nothing more.
//!
//! What is drawn of the world has records of its own that the card reads, of 24 kinds and one of a kind at the most: the materials of its model say which. Each
//! kind has a pool, made once at the start, with as many places as the game's data say. Since other pools are larger here (`crowd_room.rs`, `object_room.rs`)
//! more people, vehicles and things can be there in full than the game has. Whether its 24 have room for that nobody has looked at.
//!
//! With none left the engine does not stop itself. Whoever asks gets nothing, its record is not written, and it asks again as it changes the next time. For 23
//! of the 24 kinds it gets a number for its place all the same, worked out from nothing (the one of pool 10 gets none), and gives that back later. In a copy of
//! the engine's code three things came of it, by where the pool lies in memory: nothing; another's place goes back, and two have it; or the engine falls, at
//! +0x5244e0d. Which it would be in a game is not known, nor that any of the 24 was ever full: that is what the log is to say.
//!
//! How many places are taken stands in the pool itself. (A place given back is among them for two frames more, until the engine has it again.) It is read at
//! the one call of the function that gives the places, right after one was given, so that a peak between two looks is seen as well; and how often there was
//! none left is counted there. What the function answers goes on as it is, and nothing else of the engine's is changed. Once a second a thread of its own
//! looks at the pools, for how large they are, and says what there is to say. `LEONIDA_NATIVE_CARD_RECORDS=0`: none of it.
//!
//! Where it comes from: NOTICE.md.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_core::title_code::Code;

use super::image;

const SWITCH: &str = "LEONIDA_NATIVE_CARD_RECORDS";
/// How many kinds there are, and where the engine has the addresses of their pools, one behind the other.
const KINDS: usize = 24;
const POOLS: usize = 0x08F2_3608;
/// In a pool, sixteen bytes: the next free place with how many are taken above it (8), the bytes of a record (4) and how many places there are (4).
const NUMBERS: usize = 0x18;
/// Of the first of them: the bits of a place, whose last number means that there is none, and as many above them for how many are taken.
const PLACE_BITS: u32 = 17;
const NO_PLACE: u32 = (1 << PLACE_BITS) - 1;

/// What gives a place, whole; what takes one back, with the count; and what makes a pool.
const GIVES: (usize, Code) = (0x04F3_F960, Code::new(357, 0x77d4_3c5d_f076_372b));
const TAKES_BACK: (usize, Code) = (0x0524_4DF0, Code::new(144, 0xc023_b16a_fceb_d9f3));
const MAKES: (usize, Code) = (0x00CC_1046, Code::new(68, 0x6a72_df7a_ea8a_b98a));
/// The call of the first once the game runs. (Its other 24 are at the start, where each pool gives its first place.)
pub(crate) const ASKS: (usize, [u8; 5]) = (0x04F3_F828, [0xE8, 0x33, 0x01, 0x00, 0x00]);

/// A pool over three quarters full is named.
const NAMED: (u64, u64) = (3, 4);
/// Seconds between two lines.
const EVERY: u32 = 60;

/// What a pool says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pool {
    taken: u32,
    places: u32,
    bytes: u32,
}

/// How many places are taken, by the first of its [`NUMBERS`].
fn taken(head: u64) -> u32 {
    (head >> PLACE_BITS) as u32 & NO_PLACE
}

impl Pool {
    /// From its [`NUMBERS`]. None: that is no pool.
    fn of(numbers: [u8; 16]) -> Option<Pool> {
        let [head, rest] = [0, 8].map(|at| u64::from_le_bytes(std::array::from_fn(|i| numbers[at + i])));
        let pool = Pool { taken: taken(head), places: (rest >> 32) as u32, bytes: rest as u32 };
        (pool.places != 0 && pool.places <= NO_PLACE && pool.taken <= pool.places).then_some(pool)
    }
}

/// What was seen of one.
struct Seen {
    places: AtomicU32,
    bytes: AtomicU32,
    /// The most places taken, and below them the second of the game in which that was first seen.
    most: AtomicU64,
    /// How often it was asked with none left.
    none: AtomicU64,
}

type All = [Seen; KINDS];

impl Seen {
    const fn new() -> Seen {
        Seen { places: AtomicU32::new(0), bytes: AtomicU32::new(0), most: AtomicU64::new(0), none: AtomicU64::new(0) }
    }

    /// So many places were `taken` in the second `now` of the game. Mostly no more than that is asked: whether it is the most.
    fn highest(&self, taken: u32, now: u32) {
        if u64::from(taken) > self.most.load(Relaxed) >> 32 {
            self.most.fetch_max(u64::from(taken) << 32 | u64::from(now), Relaxed);
        }
    }

    /// A look found `pool` in the second `now` of the game.
    fn note(&self, pool: Pool, now: u32) {
        self.bytes.store(pool.bytes, Relaxed);
        self.places.store(pool.places, Relaxed);
        self.highest(pool.taken, now);
    }
}

static SEEN: All = [const { Seen::new() }; KINDS];
/// Whether our call stands in the place of the engine's, and the function that was called there.
static COUNTED: AtomicBool = AtomicBool::new(false);
static OWN: AtomicUsize = AtomicUsize::new(0);
/// Where the addresses of the pools are, and the second of the game it is: for our call, which has no time to ask.
static TABLE: AtomicUsize = AtomicUsize::new(0);
static NOW: AtomicU32 = AtomicU32::new(0);

/// Looks into the pools whose addresses begin at `pools`. (Before they are made there is nothing, and at its end the engine may give them back: so they are
/// read as what may be gone.)
fn look(pools: usize, seen: &All, now: u32) {
    let mut all = [0; 8 * KINDS];
    if !image::read(pools, &mut all) {
        return;
    }
    for (kind, seen) in seen.iter().enumerate() {
        let pool = usize::from_le_bytes(std::array::from_fn(|i| all[8 * kind + i]));
        let mut numbers = [0; 16];
        if pool != 0 && image::read(pool.wrapping_add(NUMBERS), &mut numbers) && let Some(pool) = Pool::of(numbers) {
            seen.note(pool, now);
        }
    }
}

/// How many places each pool has, once all of them are there.
fn sizes(seen: &All) -> Option<String> {
    let places = seen.each_ref().map(|seen| seen.places.load(Relaxed));
    let said = places.map(|places| places.to_string()).join(", ");
    places.iter().all(|&places| places != 0).then(|| format!("the card's small records: the game's {KINDS} pools of them have {said} places"))
}

/// What was seen so far: of each pool that was over three quarters all there is to say, and of the others one sentence.
fn line(seen: &All, counted: bool) -> Option<String> {
    let (mut said, mut others, mut fullest) = (Vec::new(), 0, (0, 0));
    for (kind, seen) in seen.iter().enumerate() {
        let (places, most, none) = (u64::from(seen.places.load(Relaxed)), seen.most.load(Relaxed), seen.none.load(Relaxed));
        if places == 0 {
            continue;
        }
        // (Asked with none left: all were taken.)
        let (taken, when) = (if none != 0 { places } else { most >> 32 }, most as u32);
        if taken * NAMED.1 > places * NAMED.0 {
            let bytes = seen.bytes.load(Relaxed);
            let asked = if counted { format!(", asked {none} times with none left") } else { String::new() };
            let first = format!("first {} min {} s into the game", when / 60, when % 60);
            said.push(format!("pool {kind} ({bytes} bytes each): at most {taken} of {places} places taken, {first}{asked}"));
        } else {
            others += 1;
            fullest = fullest.max((taken * 100 / places, kind));
        }
    }
    if others != 0 {
        let who = if said.is_empty() { format!("the {others} pools") } else { format!("the other {others}") };
        said.push(format!("none of {who} was over three quarters so far, the fullest is pool {} with {} %", fullest.1, fullest.0));
    }
    if said.is_empty() {
        return None;
    }
    if !counted {
        said.push("in this game that is by one look a second, and how often one was asked with none left is not counted".into());
    }
    Some(format!("the card's small records: {}", said.join("; ")))
}

/// What the log was told.
#[derive(Default)]
struct Told {
    sizes: bool,
    none: bool,
    last: Option<String>,
    at: u32,
}

impl Told {
    /// What it is to be told `now`: the sizes once, the first that got nothing at once, and all else once a minute if it is new.
    fn next(&mut self, seen: &All, counted: bool, now: u32) -> Vec<String> {
        let mut say = Vec::new();
        if !self.sizes && let Some(sizes) = sizes(seen) {
            self.sizes = true;
            say.push(sizes);
        }
        let first = !self.none && seen.iter().any(|seen| seen.none.load(Relaxed) != 0);
        if (first || now.saturating_sub(self.at) >= EVERY) && let Some(line) = line(seen, counted) && self.last.as_ref() != Some(&line) {
            (self.none, self.at, self.last) = (self.none | first, now, Some(line.clone()));
            say.push(line);
        }
        say
    }
}

/// Looks at the pools and says what there is to say, for good.
fn watch(pools: usize) {
    let (began, mut told) = (Instant::now(), Told::default());
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = began.elapsed().as_secs() as u32;
        NOW.store(now, Relaxed);
        look(pools, &SEEN, now);
        for line in told.next(&SEEN, COUNTED.load(Relaxed), now) {
            tracing::info!("{line}");
        }
    }
}

/// The same for the report of a crash. (It reads our own numbers alone.)
pub(crate) fn seen() -> Option<String> {
    line(&SEEN, COUNTED.load(Relaxed))
}

/// What gives a place: the pool's number, where the place's number goes, and whether to do without the lock. Nought: there was none.
type Gives = unsafe extern "system" fn(kind: u32, place: *mut u32, at_once: u8) -> usize;

/// In place of the engine's call: what it asks for it gets as before. Then it is looked at how many places are taken now; where there was none that is counted.
///
/// # Safety
/// As the function in [`OWN`]; that one is there, and the pools are those of [`TABLE`].
unsafe extern "system" fn asked(kind: u32, place: *mut u32, at_once: u8) -> usize {
    // SAFETY: the function that was called here, with what it was called with.
    let record = unsafe { std::mem::transmute::<usize, Gives>(OWN.load(Relaxed))(kind, place, at_once) };
    let Some(seen) = SEEN.get(kind as usize) else { return record };
    if record == 0 {
        seen.none.fetch_add(1, Relaxed);
        return record;
    }
    // SAFETY: the engine has just taken a place of this pool, by this very address; its threads change the number with locked instructions.
    let head = unsafe {
        let pool = ((TABLE.load(Relaxed) + 8 * kind as usize) as *const usize).read();
        (*((pool + NUMBERS) as *const AtomicU64)).load(Relaxed)
    };
    seen.highest(taken(head), NOW.load(Relaxed));
    record
}

/// Puts ours in the place of the call, if all the code is the one known here. Whether it is there; what other code there is, where the engine is another.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
unsafe fn place(base: usize) -> Result<bool, String> {
    for (at, code) in [GIVES, TAKES_BACK, MAKES] {
        let mut found = vec![0; code.length()];
        if !image::read(base + at, &mut found) || !code.is(&found) {
            return Err(format!("+{at:#x} is not the code this is for"));
        }
    }
    OWN.store(base + GIVES.0, Relaxed);
    TABLE.store(base + POOLS, Relaxed);
    // SAFETY: the caller's; the bytes are compared, and ours takes and answers what the function there does.
    match unsafe { leonida_native_loader::call_site(base + ASKS.0, &ASKS.1, asked as *const () as usize) } {
        Ok(()) => {
            COUNTED.store(true, Relaxed);
            Ok(true)
        }
        Err(e) => {
            tracing::warn!("the card's small records: how often there was none left is not counted, for the call at +{:#x} is not ours to take: {e}", ASKS.0);
            Ok(false)
        }
    }
}

/// Has the pools looked at from now on, unless the switch says otherwise or the code is another. Nothing else rests on it: the game starts either way.
///
/// # Safety
/// As [`place`].
pub(super) unsafe fn install(base: usize) {
    if !super::enabled(SWITCH) {
        tracing::info!("the card's small records: not looked at ({SWITCH}=0)");
        return;
    }
    // SAFETY: the caller's.
    if let Err(why) = unsafe { place(base) } {
        tracing::warn!("the card's small records: not looked at: {why}");
        return;
    }
    let watcher = std::thread::Builder::new().name("card-records".into()).stack_size(256 << 10).spawn(move || watch(base + POOLS));
    if let Err(e) = watcher {
        tracing::warn!("the card's small records: not looked at: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Keeps what is said.
    struct Heard(Mutex<Vec<String>>);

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
            self.0.lock().unwrap().push(format!("{}: {}", event.metadata().level(), text.0));
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    fn heard(run: impl FnOnce()) -> Vec<String> {
        let heard = std::sync::Arc::new(Heard(Mutex::default()));
        tracing::subscriber::with_default(heard.clone(), run);
        std::mem::take(&mut *heard.0.lock().unwrap())
    }

    /// Held by whoever sets [`OWN`]: there is one for all tests.
    static ONE: Mutex<()> = Mutex::new(());

    /// A pool as the engine lays it out.
    #[repr(C)]
    struct Theirs {
        /// A byte for each place: whether it is taken.
        map: *mut u8,
        memory: usize,
        first: usize,
        head: u64,
        bytes: u32,
        places: u32,
        name: u32,
    }

    /// The engine's number for the next free place, with how many are taken and how many were given back above it.
    fn head(next: u32, taken: u32, back: u64) -> u64 {
        u64::from(next) | u64::from(taken) << 17 | back << 34
    }

    fn theirs(taken: u32, places: u32, bytes: u32) -> Theirs {
        Theirs { map: std::ptr::null_mut(), memory: 0, first: 0, head: head(taken.min(0x1_FFFF), taken, 3), bytes, places, name: 0 }
    }

    fn numbers(pool: &Theirs) -> [u8; 16] {
        let mut all = [0; 16];
        all[..8].copy_from_slice(&pool.head.to_le_bytes());
        all[8..12].copy_from_slice(&pool.bytes.to_le_bytes());
        all[12..].copy_from_slice(&pool.places.to_le_bytes());
        all
    }

    fn all() -> All {
        [const { Seen::new() }; KINDS]
    }

    /// `seen` with these pools: which, the most places taken, how many it has, and the second of the game.
    fn with(pools: &[(usize, u32, u32, u32)]) -> All {
        let seen = all();
        for &(kind, taken, places, now) in pools {
            seen[kind].note(Pool { taken, places, bytes: 8 * (kind as u32 + 1) }, now);
        }
        seen
    }

    #[test]
    fn a_pool_says_how_many_places_are_taken_whatever_is_above_and_below_it() {
        let mut pool = theirs(1500, 2000, 32);
        for (next, back) in [(7, 0), (0x1_FFFF, 1), (0, (1 << 30) - 1)] {
            pool.head = head(next, 1500, back);
            assert_eq!(Pool::of(numbers(&pool)), Some(Pool { taken: 1500, places: 2000, bytes: 32 }), "{next:#x} {back:#x}");
        }
        assert_eq!(Pool::of(numbers(&theirs(0, 1, 8))), Some(Pool { taken: 0, places: 1, bytes: 8 }));
        assert_eq!(Pool::of(numbers(&theirs(2000, 2000, 8))).map(|pool| pool.taken), Some(2000), "all of them");
        // Not a pool: no places, more than the engine can count, more taken than there are.
        for (taken, places) in [(0, 0), (1, 0x2_0000), (2001, 2000)] {
            assert_eq!(Pool::of(numbers(&theirs(taken, places, 8))), None, "{taken} of {places}");
        }
    }

    #[test]
    fn the_most_is_kept_with_the_second_it_was_first_seen_in() {
        let seen = all();
        let pool = |taken| Pool { taken, places: 100, bytes: 32 };
        let most = || (seen[9].most.load(Relaxed) >> 32, seen[9].most.load(Relaxed) as u32);
        for (taken, now, is) in [(10, 5, (10, 5)), (40, 65, (40, 65)), (30, 70, (40, 65)), (40, 80, (40, 65)), (41, 81, (41, 81))] {
            seen[9].note(pool(taken), now);
            assert_eq!(most(), is, "{taken} at {now}");
        }
        assert_eq!((seen[9].places.load(Relaxed), seen[9].bytes.load(Relaxed)), (100, 32));
    }

    #[test]
    fn a_look_reads_the_pools_that_are_there_and_no_other() {
        let (few, many) = (theirs(3, 10, 32), theirs(700, 900, 912));
        let mut pools = [0usize; KINDS];
        // Not made yet, nothing behind the address, and two that are there.
        (pools[5], pools[9], pools[16]) = (0x10, &raw const few as usize, &raw const many as usize);
        let seen = all();
        look(pools.as_ptr() as usize, &seen, 12);
        let places = seen.each_ref().map(|seen| seen.places.load(Relaxed));
        assert_eq!((places[9], places[16], places.iter().filter(|&&places| places != 0).count()), (10, 900, 2));
        assert_eq!((seen[9].most.load(Relaxed), seen[16].most.load(Relaxed)), (3 << 32 | 12, 700 << 32 | 12));
        // Not even the addresses can be read.
        look(0x10, &seen, 13);
        assert_eq!(seen[9].most.load(Relaxed), 3 << 32 | 12);
    }

    #[test]
    fn the_sizes_are_said_once_all_pools_are_there() {
        let most: Vec<_> = (0..KINDS).map(|kind| (kind, 1, 100 + kind as u32, 1)).collect();
        assert_eq!(sizes(&with(&most[1..])), None);
        let said = sizes(&with(&most)).unwrap();
        assert!(said.starts_with("the card's small records: the game's 24 pools of them have 100, 101, 102, ") && said.ends_with(", 122, 123 places"), "{said}");
    }

    #[test]
    fn a_pool_over_three_quarters_is_named_and_the_others_are_one_sentence() {
        assert_eq!(line(&all(), true), None);
        // Three quarters are not over them.
        let seen = with(&[(5, 750, 1000, 3), (9, 2, 10, 4)]);
        assert_eq!(line(&seen, true).unwrap(), "the card's small records: none of the 2 pools was over three quarters so far, the fullest is pool 5 with 75 %");
        seen[5].note(Pool { taken: 751, places: 1000, bytes: 48 }, 1872);
        assert_eq!(
            line(&seen, true).unwrap(),
            "the card's small records: pool 5 (48 bytes each): at most 751 of 1000 places taken, first 31 min 12 s into the game, asked 0 times with none left; \
             none of the other 1 was over three quarters so far, the fullest is pool 9 with 20 %"
        );
        // One that had none left is named, and was full then, whatever was seen of it.
        seen[9].note(Pool { taken: 3, places: 10, bytes: 80 }, 1900);
        seen[9].none.fetch_add(7, Relaxed);
        assert_eq!(
            line(&seen, true).unwrap(),
            "the card's small records: pool 5 (48 bytes each): at most 751 of 1000 places taken, first 31 min 12 s into the game, asked 0 times with none left; \
             pool 9 (80 bytes each): at most 10 of 10 places taken, first 31 min 40 s into the game, asked 7 times with none left"
        );
        // Without our call nobody knows how often.
        let said = line(&seen, false).unwrap();
        assert!(!said.contains("with none left;") && said.ends_with("; in this game that is by one look a second, and how often one was asked with none left is not counted"), "{said}");
    }

    #[test]
    fn the_first_that_got_nothing_is_said_at_once_and_all_else_once_a_minute() {
        let seen = with(&[(9, 2, 10, 1)]);
        let mut told = Told::default();
        let mut next = |now| told.next(&seen, true, now).len();
        assert_eq!([1, 30, 59].map(&mut next), [0; 3]);
        assert_eq!([60, 61, 120, 500].map(&mut next), [1, 0, 0, 0], "the same is not said twice");
        seen[9].note(Pool { taken: 4, places: 10, bytes: 80 }, 501);
        assert_eq!([501, 502].map(&mut next), [1, 0], "the last line was long ago");
        // The last one was three seconds ago, and it is said all the same.
        seen[9].none.fetch_add(1, Relaxed);
        assert_eq!([504, 505].map(&mut next), [1, 0], "at once");
        // From then on others wait their minute, whichever pool it is.
        seen[3].note(Pool { taken: 1, places: 10, bytes: 32 }, 506);
        seen[3].none.fetch_add(1, Relaxed);
        assert_eq!([506, 563, 564, 565].map(&mut next), [0, 0, 1, 0]);
    }

    #[test]
    fn the_sizes_come_first_and_only_once() {
        let most: Vec<_> = (0..KINDS).map(|kind| (kind, 1, 100, 1)).collect();
        let (seen, mut told) = (with(&most), Told::default());
        let first = told.next(&seen, true, 2);
        assert!(matches!(&first[..], [one] if one.contains("24 pools of them have")), "{first:?}");
        assert!(told.next(&seen, true, 3).is_empty());
    }

    /// Some 4,500 places of another pool went in under four seconds in a player's game. A look a second sees where that leads, not how high it went.
    #[test]
    fn a_peak_between_two_looks_is_kept_with_its_second() {
        static POOL: Mutex<usize> = Mutex::new(0);
        /// Takes a hundred places at a time.
        unsafe extern "system" fn gives(_: u32, _: *mut u32, _: u8) -> usize {
            let pool = *POOL.lock().unwrap() as *mut Theirs;
            // SAFETY: the pool below, which this thread alone uses.
            unsafe { (*pool).head += 100 << PLACE_BITS };
            pool as usize
        }
        const KIND: usize = 20;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let pool: *mut Theirs = Box::leak(Box::new(theirs(0, 1000, 76)));
        *POOL.lock().unwrap() = pool as usize;
        let table = Box::leak(Box::new([0usize; KINDS]));
        table[KIND] = pool as usize;
        let table = table.as_ptr() as usize;
        OWN.store(gives as *const () as usize, Relaxed);
        TABLE.store(table, Relaxed);
        let most = || (SEEN[KIND].most.load(Relaxed) >> 32, SEEN[KIND].most.load(Relaxed) as u32);
        let take = |times: u32, now: u32| {
            NOW.store(now, Relaxed);
            // SAFETY: the function above, which writes no number.
            (0..times).for_each(|_| assert_ne!(unsafe { asked(KIND as u32, std::ptr::null_mut(), 0) }, 0));
        };
        look(table, &SEEN, 40);
        take(7, 41);
        assert_eq!(most(), (700, 41));
        // All given back before the next look.
        // SAFETY: as above.
        unsafe { (*pool).head = head(0, 200, 5) };
        look(table, &SEEN, 42);
        assert_eq!(most(), (700, 41));
        // As high again is no new highest; higher is.
        take(5, 43);
        assert_eq!(most(), (700, 41));
        take(1, 44);
        assert_eq!(most(), (800, 44));
        assert!(line(&SEEN, true).unwrap().contains("pool 20 (76 bytes each): at most 800 of 1000 places taken, first 0 min 44 s into the game, asked 0 times"));
    }

    #[test]
    fn what_the_engine_answers_goes_on_and_only_no_place_is_counted() {
        static ASKED: Mutex<Vec<(u32, usize, u8)>> = Mutex::new(Vec::new());
        /// Kind 3 and what is no kind have no place.
        unsafe extern "system" fn gives(kind: u32, place: *mut u32, at_once: u8) -> usize {
            ASKED.lock().unwrap().push((kind, place as usize, at_once));
            // SAFETY: the test's own number.
            unsafe { place.write(kind + 100) };
            if kind == 3 || kind as usize >= KINDS { 0 } else { 0x1_2345_6780 + kind as usize }
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let pool = Box::leak(Box::new(theirs(0, 10, 8)));
        let table = Box::leak(Box::new([&raw const *pool as usize; KINDS]));
        OWN.store(gives as *const () as usize, Relaxed);
        TABLE.store(table.as_ptr() as usize, Relaxed);
        let mut number = 0;
        let at = &raw mut number;
        // SAFETY: the function above, and a number of ours.
        let ask = |kind, at_once| (unsafe { asked(kind, at, at_once) }, unsafe { at.read() });
        let none = || SEEN.each_ref().map(|seen| seen.none.load(Relaxed));
        let before = none();
        assert_eq!((ask(2, 0), ask(4, 1)), ((0x1_2345_6782, 102), (0x1_2345_6784, 104)));
        assert_eq!(none(), before);
        assert_eq!((ask(3, 1), ask(3, 0), ask(24, 0), ask(0xFFFF_FFFF - 100, 0)), ((0, 103), (0, 103), (0, 124), (0, 0xFFFF_FFFF)));
        assert_eq!(std::array::from_fn::<_, KINDS, _>(|kind| none()[kind] - before[kind]), std::array::from_fn(|kind| if kind == 3 { 2 } else { 0 }));
        let asked = std::mem::take(&mut *ASKED.lock().unwrap());
        assert_eq!(asked, [(2, 0), (4, 1), (3, 1), (3, 0), (24, 0), (0xFFFF_FFFF - 100, 0)].map(|(kind, at_once)| (kind, at as usize, at_once)));
    }

    #[test]
    fn where_the_code_is_another_it_stays_out_and_says_so() {
        // (Nothing is there at all: what is compared is read by Windows' leave.)
        const NOWHERE: usize = 0x7000_0000_0000;
        // SAFETY: nothing is written before all the code was found.
        let said = heard(|| unsafe { install(NOWHERE) });
        assert!(matches!(&said[..], [one] if one.starts_with("WARN: the card's small records: not looked at: ") && one.contains("+0x4f3f960")), "{said:?}");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_code_is_this_builds_and_the_call_goes_to_what_gives_a_place() {
        let to = i32::from_le_bytes(ASKS.1[1..].try_into().unwrap());
        assert_eq!((ASKS.0 + 5).wrapping_add_signed(to as isize), GIVES.0);
        let Some(file) = super::super::mapped::program() else { return };
        let is = |rva: usize, len: usize| super::super::mapped::code(&file, rva, len).expect("in the file");
        for (at, code) in [GIVES, TAKES_BACK, MAKES] {
            assert!(code.is(is(at, code.length())), "+{at:#x}");
        }
        assert_eq!(is(ASKS.0, 5), ASKS.1);
    }

    /// What stands in the world, as far as the engine's code here reads it.
    #[repr(C)]
    struct Thing {
        functions: *const [usize; 8],
        owner: usize,
        kind: u32,
        place: i32,
        /// 1: does without the lock; 2: its record is to be written.
        flags: u8,
        record: [u64; 8],
    }

    /// The engine's own code gives the places, takes them back and counts, in a copy of the program with our call in it.
    #[test]
    #[ignore = "needs the game's program (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn the_engines_own_code_counts_as_it_is_read_here_and_one_without_a_place_is_counted() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        const KIND: usize = 9;
        const WRITES: usize = 0x04F3_F7B0;
        const GIVES_BACK: usize = 0x000B_44B0;
        const FRAME_ENDS: usize = 0x0524_4D50;
        extern "system" fn copies(to: *mut u8, from: *const u8, bytes: usize) -> *mut u8 {
            // SAFETY: the engine's own request.
            unsafe { std::ptr::copy(from, to, bytes) };
            to
        }
        extern "system" fn bytes(_: usize) -> u32 {
            32
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let base = super::super::mapped::mapped();
        // SAFETY: bytes of the copy, of which nothing runs yet.
        let change = |at: usize, by: u8| unsafe { *((base + at) as *mut u8) ^= by };

        // One byte of the engine's is another: nothing is changed.
        for (at, code) in [GIVES, TAKES_BACK, MAKES] {
            for byte in [0, code.length() - 1] {
                change(at + byte, 1);
                // SAFETY: the copy.
                let said = unsafe { place(base) }.unwrap_err();
                assert!(said.contains(&format!("+{at:#x}")), "{said}");
                change(at + byte, 1);
            }
        }
        // SAFETY: bytes of the copy.
        let call = || unsafe { ((base + ASKS.0) as *const [u8; 5]).read() };
        assert_eq!(call(), ASKS.1);
        // The call alone is another, a mod's: that stays, and the pools are looked at all the same.
        change(ASKS.0 + 1, 1);
        let theirs_now = call();
        let mut is = None;
        // SAFETY: the copy.
        let said = heard(|| is = Some(unsafe { place(base) }));
        assert_eq!((is, call(), COUNTED.load(Relaxed)), (Some(Ok(false)), theirs_now, false));
        assert!(matches!(&said[..], [one] if one.starts_with("WARN: ") && one.contains("+0x4f3f828")), "{said:?}");
        change(ASKS.0 + 1, 1);
        // SAFETY: the copy, as it was.
        assert_eq!((unsafe { place(base) }, COUNTED.load(Relaxed)), (Ok(true), true));
        assert!(call()[0] == 0xE8 && call() != ASKS.1);

        // A pool of three places, made as the engine makes it. (Kept for good: the engine has its address.) Who asks with none left is told a number worked out
        // from where the pool lies. It lies so that this is none the engine takes for a place.
        const FROM_NOTHING: u32 = 0x9000_0001;
        let first = 0x20_0000_0000 - 32 * FROM_NOTHING as usize;
        // SAFETY: memory of our own, at an address nobody has.
        let whole = unsafe { VirtualAlloc((first & !0xFFFF) as *const _, 0x2_0000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_eq!(whole, first & !0xFFFF, "somebody lies there");
        let memory = first as *mut [u32; 8];
        // SAFETY: the memory above.
        unsafe { memory.cast::<[[u32; 8]; 3]>().write([1, 2, NO_PLACE].map(|next| [next, 0, 0, 0, 0, 0, 0, 0])) };
        let map = Box::leak(Box::new([0u8; 4])).as_mut_ptr();
        let pool: *mut Theirs =
            Box::leak(Box::new(Theirs { map, memory: memory as usize, first: memory as usize, head: 0, bytes: 32, places: 3, name: 0 }));
        // SAFETY: the copy's data and its table of imports (`memcpy`), writable.
        unsafe {
            ((base + POOLS + 8 * KIND) as *mut usize).write(pool as usize);
            ((base + 0x0679_4358) as *mut usize).write(copies as *const () as usize);
            // (The lock that 23 of the 24 kinds ask under, taken and given back: there is one thread here.)
            for at in [0x4B40, 0x04D9_DAB0] {
                ((base + at) as *mut u8).write(0xC3);
            }
        }
        let seen = all();
        let now = |second: u32| {
            look(base + POOLS, &seen, second);
            // SAFETY: the pool above, which only this thread uses.
            Pool::of(numbers(&unsafe { pool.read_volatile() })).unwrap().taken
        };
        // SAFETY: the engine's functions in the copy, with their signatures.
        let (writes, gives_back, frame_ends) = unsafe {
            (
                std::mem::transmute::<usize, extern "system" fn(*mut Thing)>(base + WRITES),
                std::mem::transmute::<usize, extern "system" fn(u32, u32)>(base + GIVES_BACK),
                std::mem::transmute::<usize, extern "system" fn()>(base + FRAME_ENDS),
            )
        };
        // Nothing to do before; what its record is made of is in it; 32 bytes.
        let functions = [0, 0, 0, base + 0x0595_5790, 0, base + 0x0037_44E0, bytes as *const () as usize, 0];
        let mut things: [Thing; 4] =
            std::array::from_fn(|i| Thing { functions: &raw const functions, owner: 0, kind: KIND as u32, place: -1, flags: 2, record: [0x0101_0101_0101_0101 * (i as u64 + 1); 8] });
        let none = || SEEN[KIND].none.load(Relaxed);
        let before = none();
        for i in 0..3 {
            writes(&raw mut things[i]);
            assert_eq!((things[i].place, things[i].flags, now(i as u32)), (i as i32, 0, i as u32 + 1));
            // SAFETY: one of the three records.
            assert_eq!(unsafe { memory.add(i).read_volatile() }, [0x0101_0101 * (i as u32 + 1); 8]);
        }
        // The fourth gets none, twice, and wants its record written still. Its number is no place.
        for times in 1..=2 {
            writes(&raw mut things[3]);
            assert_eq!((things[3].place, things[3].flags, now(9), none() - before), (FROM_NOTHING as i32, 2, 3, times));
        }
        // One that asks without the lock, as the kind of pool 10 does, gets none either, and is told so.
        (things[3].place, things[3].flags) = (-1, 3);
        writes(&raw mut things[3]);
        assert_eq!((things[3].place, things[3].flags, now(9), none() - before), (-1, 3, 3, 3));
        things[3].flags = 2;
        // One is given back, for the engine two frames later.
        gives_back(KIND as u32, 1);
        frame_ends();
        assert_eq!(now(10), 3);
        frame_ends();
        assert_eq!(now(11), 2);
        writes(&raw mut things[3]);
        assert_eq!((things[3].place, things[3].flags, now(12), none() - before), (1, 0, 3, 3));
        assert_eq!(seen[KIND].most.load(Relaxed), 3 << 32 | 2);

        // Three are taken and given back, and nobody looked: our call has seen it.
        for place in 0..3 {
            gives_back(KIND as u32, place);
        }
        frame_ends();
        frame_ends();
        assert_eq!(now(13), 0);
        SEEN[KIND].most.store(0, Relaxed);
        NOW.store(77, Relaxed);
        for thing in &mut things[..3] {
            (thing.place, thing.flags) = (-1, 2);
            writes(thing);
        }
        for thing in &things[..3] {
            gives_back(KIND as u32, thing.place as u32);
        }
        frame_ends();
        frame_ends();
        assert_eq!((now(14), SEEN[KIND].most.load(Relaxed)), (0, 3 << 32 | 77));
    }
}
