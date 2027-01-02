//! Places in the table of instances are given out by the block.
//!
//! Whoever brings a thing's instance up to date for the card takes a place in the frame's table for it: one more on a count that all the engine's threads
//! share. Nearly all the time that function takes is the wait for the count's line of the cache, which the others have just written. Here a thread takes
//! [`BLOCK`] places at once and gives them out one by one, until the engine begins the table anew. A few places of a frame stay empty; nobody has their
//! number. Where the table is nearly full ([`SPARE`]) the engine's own function counts, one by one, and says when there are no more.
//!
//! `LEONIDA_NATIVE_INSTANCE_BLOCKS=0`: the engine's own count. (origin: NOTICE.md)
use std::cell::Cell;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicUsize, Ordering::*};

use super::image;

const SWITCH: &str = "LEONIDA_NATIVE_INSTANCE_BLOCKS";

/// The function that takes a place (none: 0xffff), and the one that begins the table anew: where, how long, the blake3 of all of it, the bytes that are moved and
/// where in them an address relative to the code is.
struct Code {
    at: usize,
    long: usize,
    is: &'static str,
    entry: &'static [u8],
    relative: [usize; 1],
}
const TAKES: Code = Code {
    at: 0x4E4_62A0,
    long: 33,
    is: "cfa25e41a39b8c925b43f3afad56db763e2ddfcb13fbec9115d05ef731c82238",
    entry: &[0x66, 0xB8, 0x01, 0x00, 0x66, 0xF0, 0x0F, 0xC1, 0x05, 0xCB, 0x01, 0x5C, 0x03],
    relative: [9],
};
const BEGINS: Code = Code {
    at: 0x30_71D0,
    long: 31,
    is: "d783680ded7a14e5c20bf3cec21e1155469931435ec1cde7590a9bb11d61357f",
    entry: &[0x31, 0xC0, 0x66, 0x89, 0x05, 0xA5, 0xF2, 0x0F, 0x08],
    relative: [5],
};
/// The count, 16 bits, and how many places there are, 32.
const COUNT: usize = 0x840_6478;
const PLACES: usize = 0x840_643C;

const BLOCK: u16 = 16;
/// With fewer places left than this nobody takes a block: far more than a block for each of the engine's threads.
const SPARE: u32 = 1024;

static BASE: AtomicUsize = AtomicUsize::new(0);
static TAKE: AtomicUsize = AtomicUsize::new(0);
static BEGIN: AtomicUsize = AtomicUsize::new(0);
/// Which of the engine's tables this is: blocks of the one before do not count.
static TABLE: AtomicU32 = AtomicU32::new(1);

/// What a thread has of a table.
#[derive(Clone, Copy)]
struct Block {
    table: u32,
    next: u16,
    end: u16,
}

thread_local! {
    static HAS: Cell<Block> = const { Cell::new(Block { table: 0, next: 0, end: 0 }) };
}

extern "system" fn take() -> u32 {
    let table = TABLE.load(Acquire);
    let has = HAS.get();
    if has.table == table && has.next != has.end {
        HAS.set(Block { next: has.next + 1, ..has });
        return has.next.into();
    }
    let base = BASE.load(Relaxed);
    // SAFETY: two words of the program's, which was compared.
    let (count, places) = unsafe { (AtomicU16::from_ptr((base + COUNT) as *mut u16), ((base + PLACES) as *const u32).read()) };
    if u32::from(count.load(Relaxed)) + SPARE < places.min(0xFFFF) {
        let first = count.fetch_add(BLOCK, SeqCst);
        HAS.set(Block { table, next: first + 1, end: first + BLOCK });
        return first.into();
    }
    // SAFETY: what the detour left there: the engine's function, with this signature.
    unsafe { std::mem::transmute::<usize, extern "system" fn() -> u32>(TAKE.load(Acquire))() }
}

extern "system" fn begin() {
    // SAFETY: as above.
    unsafe { std::mem::transmute::<usize, extern "system" fn()>(BEGIN.load(Acquire))() };
    TABLE.fetch_add(1, AcqRel);
}

/// # Safety
/// As [`super::install`].
unsafe fn place(base: usize) -> Result<(), String> {
    for code in [&TAKES, &BEGINS] {
        let mut there = vec![0; code.long];
        if !image::read(base + code.at, &mut there) || blake3::hash(&there).to_hex().as_str() != code.is {
            return Err(format!("other code at +{:#x}", code.at));
        }
    }
    BASE.store(base, Relaxed);
    // (The one that begins a table goes first: without the other it changes nothing.)
    for (code, ours, original) in [(&BEGINS, begin as *const () as usize, &BEGIN), (&TAKES, take as *const () as usize, &TAKE)] {
        // SAFETY: by contract; all of both functions was compared.
        unsafe { leonida_native_loader::detour(base + code.at, code.entry, &code.relative, ours, original) }.map_err(|e| format!("+{:#x}: {e}", code.at))?;
    }
    Ok(())
}

/// # Safety
/// As [`super::install`].
pub(super) unsafe fn install(base: usize) {
    if crate::title::BUILD != image::BUILD {
        return;
    }
    if !super::enabled(SWITCH) {
        return tracing::info!("the engine: instances take their places one by one ({SWITCH})");
    }
    // SAFETY: by contract.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!("the engine: instances take their places {BLOCK} at a time ({SWITCH})"),
        Err(why) => tracing::warn!("the engine: instances take their places one by one: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::mapped;
    use super::*;
    use std::collections::HashSet;
    use std::sync::Barrier;

    type Take = extern "system" fn() -> u32;

    /// The engine's two functions in the program at `base`, and a table of `places` begun anew.
    fn table(base: usize, places: u32) -> Take {
        // SAFETY: a program laid out for the test, of which only these two run.
        unsafe {
            ((base + PLACES) as *mut u32).write(places);
            std::mem::transmute::<usize, extern "system" fn()>(base + BEGINS.at)();
            std::mem::transmute(base + TAKES.at)
        }
    }

    fn by_threads(take: Take, threads: usize, each: usize) -> (Vec<u32>, std::time::Duration) {
        let (ready, all) = (Barrier::new(threads), std::sync::Mutex::new(Vec::new()));
        let longest = std::sync::Mutex::new(std::time::Duration::ZERO);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    let mut own = Vec::with_capacity(each);
                    ready.wait();
                    let from = std::time::Instant::now();
                    own.extend((0..each).map(|_| take() & 0xFFFF));
                    let took = from.elapsed();
                    all.lock().unwrap().extend(own);
                    let mut longest = longest.lock().unwrap();
                    *longest = took.max(*longest);
                });
            }
        });
        (all.into_inner().unwrap(), longest.into_inner().unwrap())
    }

    /// (One test, for the functions' places are in statics, and in a process of its own, for the room for a page near the program.) Needs the game's program.
    #[test]
    fn every_instance_has_a_place_of_its_own_and_a_full_table_says_so() {
        if !mapped::alone() {
            return;
        }
        let Some(file) = mapped::program() else { return };
        let (engines, ours) = (mapped::laid_out(&file), mapped::laid_out(&file));
        // Other code stays as it is.
        for code in [&TAKES, &BEGINS] {
            let last = (ours + code.at + code.long - 1) as *mut u8;
            // SAFETY (both): a program laid out for the test, of which nothing runs.
            unsafe { *last ^= 1 };
            assert!(unsafe { place(ours) }.is_err());
            assert!(image::matches(ours, TAKES.at, TAKES.entry) && image::matches(ours, BEGINS.at, BEGINS.entry));
            // SAFETY: as above.
            unsafe { *last ^= 1 };
        }
        // SAFETY: as above.
        unsafe { place(ours) }.unwrap();
        // Three tables one after the other, each with places from nought on that nobody else has.
        for _ in 0..3 {
            let (all, _) = by_threads(table(ours, 16_000), 8, 1_000);
            let places: HashSet<u32> = all.iter().copied().collect();
            assert_eq!((places.len(), places.contains(&0)), (8_000, true));
            assert!(places.iter().all(|&place| place < 8_000 + 8 * u32::from(BLOCK)));
        }
        // A table for fewer than is asked for: each place once, and after that none, as with the engine's own.
        let (all, _) = by_threads(table(ours, 3_000), 8, 1_000);
        let places: Vec<u32> = all.iter().copied().filter(|&place| place != 0xFFFF).collect();
        assert!(places.iter().all(|&place| place < 2_999) && places.len() > 2_999 - 8 * usize::from(BLOCK), "{}", places.len());
        assert_eq!(places.iter().collect::<HashSet<_>>().len(), places.len());
        // A small one is the engine's alone.
        let [theirs, same] = [engines, ours].map(|base| {
            let take = table(base, 100);
            (0..130).map(|_| take() & 0xFFFF).collect::<Vec<_>>()
        });
        assert_eq!(theirs, same);
        assert_eq!((theirs[98], theirs[99]), (98, 0xFFFF));
        // The time of both, for people.
        for threads in [1, 4, 8] {
            let [theirs, same] = [engines, ours].map(|base| (0..9).map(|_| by_threads(table(base, 60_000), threads, 40_000 / threads).1).min().unwrap());
            println!("{threads} threads: {:.1} ns a place by the engine's count, {:.1} by ours", theirs.as_secs_f64() * 1e9 / (40_000 / threads) as f64, same.as_secs_f64() * 1e9 / (40_000 / threads) as f64);
        }
    }
}
