//! What the title keeps for each quality level of its global illumination, and what a change of
//! level leaves behind (build 1.0.2.1 only). Three things, all off by default:
//!
//! - **Full-detail reflections** (F1's `full_reflections`, `LEONIDA_FULL_REFLECTIONS=1`). The title's table of levels says,
//!   for each of its three kinds of reflecting surface, whether reflections are traced on half the
//!   grid. They are at every level but Ultra. The switch takes that one choice of Ultra's for the
//!   levels below it ([`full_grids`]): none of Ultra's other costs, no code of the title's and no
//!   shader changed. Another switch of the title's says that a picture of half the grid is to be
//!   enlarged, and the title leaves it on: water and glass then take the passes of the half grid, and
//!   the sea shows no reflection at all. It is held off while the table has the full grid ([`enlarging`]).
//! - **Ultra's ranges** (with `LEONIDA_RT_GI_ULTRA=1`, which lets that level run). Every frame
//!   reset the title takes the reciprocal of the length of three ranges of the level. Ultra ships
//!   with three ranges of no length, which no other level has: the reciprocals are infinite. They
//!   are given Medium's ([`ranges`]).
//! - **The reflections' tile lists** (with `LEONIDA_RT_GI_ULTRA=1`). Traced on the full grid the
//!   reflections need one list of tiles instead of two, and the title puts the first list's buffer
//!   and view in the second one's slots. Back at a lower level it makes each list from the object
//!   its slot holds: one buffer for both, and a pass that reads one list finds the other's tiles
//!   (reflections in squares until the next start). The second list gets its own objects back
//!   before the title's set-up runs ([`with_own_lists`]). Also from the first time on that the raw
//!   reflections put the title on the full grid (`crate::raw_reflections`).
//!
//! Without the switches nothing is written. Where F1 may turn the full-detail reflections on in play, the table is kept in
//! mind and the lists' set-up is detoured at the start, and the change is a change of level like any other to the title:
//! its frame reset is asked for where a frame begins ([`frame_begins`]), and the switches are written as it begins
//! ([`resetting`]), before anything of it is made again and while nothing draws.
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::time::Instant;

use leonida_game::hooks::{GiLevels, ReflectionLists};
use leonida_game::settings::Target;

/// The set-up of the reflections as it was.
static SETUP: AtomicUsize = AtomicUsize::new(0);
/// The addresses of the lists' slots: buffers, then views; the first list's, then the second's.
static SLOTS: OnceLock<[(usize, usize); 2]> = OnceLock::new();
/// The second list's own objects while its slots hold the first list's.
static KEPT: [Slots; 2] = [const { [const { AtomicUsize::new(0) }; ReflectionLists::KINDS] }; 2];

type Slots = [AtomicUsize; ReflectionLists::KINDS];

/// Where the table is, once F1 may change its switches in play.
static TABLE: AtomicUsize = AtomicUsize::new(0);
/// The option as F1 has it now, as the table has it, and when F1 last changed it ([`now_ms`]).
static WANTED: AtomicBool = AtomicBool::new(false);
static WRITTEN: AtomicBool = AtomicBool::new(false);
static CHANGED_MS: AtomicU64 = AtomicU64::new(0);
/// Where the title says that reflections of half the grid are to be enlarged, and what it said before that was held off
/// (0: nothing to give back).
static ENLARGE: AtomicUsize = AtomicUsize::new(0);
static ENLARGED: AtomicU8 = AtomicU8::new(0);
/// Where the table's first switch of the half grid is, which every level below Ultra has alike.
static HALF: AtomicUsize = AtomicUsize::new(0);
/// Whether `LEONIDA_RT_GI_ULTRA` lets Ultra run.
static ULTRA: AtomicBool = AtomicBool::new(false);
/// The reset is asked for once a change has stood this long, for it takes about a second.
const STANDS_MS: u64 = 600;

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// F1 has the option at `value` now.
fn changed(value: Option<f64>) {
    WANTED.store(value == Some(1.0), Relaxed);
    CHANGED_MS.store(now_ms(), Relaxed);
}

/// The title's render thread begins a frame: its frame reset is asked for while a change stands and is not taken.
pub fn frame_begins() {
    let (enlarge, half) = (ENLARGE.load(Relaxed), HALF.load(Relaxed));
    if enlarge != 0 && half != 0 {
        // SAFETY: a byte and an aligned dword of the title's data (`install`), which it reads and writes whole.
        let (enlarge, half) = unsafe { (AtomicU8::from_ptr(enlarge as *mut u8), AtomicU32::from_ptr(half as *mut u32)) };
        enlarging(enlarge, &ENLARGED, half.load(Relaxed) != 0);
    }
    if WANTED.load(Relaxed) != WRITTEN.load(Relaxed)
        && TABLE.load(Relaxed) != 0
        && now_ms().saturating_sub(CHANGED_MS.load(Relaxed)) >= STANDS_MS
    {
        leonida_hle::dlss::reset_again();
    }
}

/// The title's frame reset begins, before it makes anything again: the switches as F1 has them.
pub fn resetting() {
    let (table, full) = (TABLE.load(Relaxed), WANTED.load(Relaxed));
    if table == 0 || WRITTEN.swap(full, Relaxed) == full {
        return;
    }
    // (The raw reflections, whose turn came just before, may hold the full grid: they give this back then.)
    if !crate::raw_reflections::held_grid(full) {
        // SAFETY: the title's table, checked at the start, in its writable data; nothing draws while the reset runs, on
        // this thread, and the reset reads it further on.
        unsafe { switch_grids(table, full) };
    }
    leonida_gpu::indirect::lighting(full, ULTRA.load(Relaxed));
    tracing::info!(full, "global illumination: the reflections' grid changed by F1, at the title's frame reset (full_reflections)");
}

/// Has the title enlarge its reflections only where they are of `half` the grid: held off on the full one at every frame, for
/// its settings may set it anew, and as it `was` again behind that. (The raw reflections hold it off too,
/// `crate::raw_reflections`: whichever comes first keeps what it was.)
fn enlarging(enlarge: &AtomicU8, was: &AtomicU8, half: bool) {
    if half {
        let was = was.swap(0, Relaxed);
        if was != 0 {
            let _ = enlarge.compare_exchange(0, was, Relaxed, Relaxed);
        }
    } else {
        let now = enlarge.swap(0, Relaxed);
        if now != 0 {
            was.store(now, Relaxed);
        }
    }
}

/// Writes the three switches of the half grid at every level below Ultra: off for the `full` grid, on as shipped.
///
/// # Safety
/// `table` is a table of [`GiLevels::SIZE`] bytes that may be written, on 4 bytes.
unsafe fn switch_grids(table: usize, full: bool) {
    for at in (0..GiLevels::ULTRA).flat_map(|row| (0..3).map(move |i| row * GiLevels::ROW + GiLevels::HALF_GRID + 4 * i)) {
        // SAFETY: inside the table (the caller).
        unsafe { AtomicU32::from_ptr((table + at) as *mut u32) }.store(u32::from(!full), Relaxed);
    }
}

/// Places what the switches ask for in the image at `base`, and what F1 needs to turn the full grid on and off in play.
/// Call before the title runs, once its frame reset is hooked.
pub fn install(blake3_hex: &str, base: usize) {
    let full = leonida_hle::settings::full_reflections();
    let changes = leonida_hle::settings::changes(Target::FullReflections);
    // (Read as the settings read it, which hold the level at High without it.)
    let ultra = std::env::var("LEONIDA_RT_GI_ULTRA").is_ok_and(|v| v.trim() == "1");
    if !full && !ultra && !changes {
        return;
    }
    ULTRA.store(ultra, Relaxed);
    // Four times the groups for the passes that go by the screen's tiles, where a card may not run as many at once.
    leonida_gpu::indirect::lighting(full, ultra);
    let hooks = leonida_game::hooks::hooks(blake3_hex);
    let Some(levels) = hooks.and_then(|h| h.gi_levels) else {
        tracing::warn!("global illumination: no table of levels known for this build, its levels are left as they are");
        return;
    };
    let start = base + levels.table;
    // SAFETY: the table is for this exact image (its hash), mapped at `base` with its `SIZE` bytes
    // of data in it; no title code runs yet.
    let table = unsafe { std::slice::from_raw_parts(start as *const u8, GiLevels::SIZE) }.to_vec();
    let shipped = full_grids(&table).is_some();
    // SAFETY: as above, at the offsets of the build's code.
    let code = |at: usize, len: usize| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }.to_vec();
    match leonida_game::raw_reflections::raw_reflections(blake3_hex).filter(|build| build.mismatch(code).is_none()) {
        Some(build) => {
            HALF.store(start + GiLevels::HALF_GRID, Relaxed);
            ENLARGE.store(base + build.upscale, Relaxed);
        }
        None => tracing::warn!("reflections: the game's code is not as known: in full detail, water and glass can go without theirs"),
    }
    if full {
        write(start, &table, full_grids(&table), "reflections on the full grid at every level (LEONIDA_FULL_REFLECTIONS)");
    }
    if ultra {
        write(start, &table, ranges(&table), "Ultra given Medium's ranges for its three of no length (LEONIDA_RT_GI_ULTRA)");
    }
    // (From the full grid back to the half one the lists are to be two again, as from Ultra to a level below.)
    let kept_apart = (ultra || changes)
        && match keep_lists_apart(blake3_hex, base) {
            Ok(()) => true,
            Err(why) => {
                tracing::warn!("reflections: they can break into squares after Ultra: {why}");
                false
            }
        };
    if changes && shipped && kept_apart {
        WANTED.store(full, Relaxed);
        WRITTEN.store(full, Relaxed);
        TABLE.store(start, Relaxed);
        leonida_hle::settings::taken_by(Target::FullReflections, changed);
    }
}

/// Bytes of the table to write at an offset.
type Change = (usize, Vec<u8>);

/// Writes `changes` over the `table` at `start`, each whole by itself, or says why not.
fn write(start: usize, table: &[u8], changes: Option<Vec<Change>>, what: &str) {
    let Some(changes) = changes else {
        tracing::warn!("global illumination: the table of levels is not as the title ships it, left alone: not done: {what}");
        return;
    };
    let done = changes.iter().try_for_each(|(at, new)| {
        // SAFETY: inside the title's table, read just before, which no title code reads yet; the
        // patch compares the bytes first.
        unsafe { leonida_loader::patch(start + at, &table[*at..at + new.len()], new) }
    });
    match done {
        Ok(()) => tracing::info!("global illumination: {what}"),
        Err(e) => tracing::warn!("global illumination: not done whole: {what}: {e}"),
    }
}

/// The dword of `row` at `at`.
fn word(table: &[u8], row: usize, at: usize) -> Option<u32> {
    let at = row * GiLevels::ROW + at;
    Some(u32::from_le_bytes(table.get(at..at + 4)?.try_into().ok()?))
}

/// The half grid's switches turned off at every level below Ultra; `None` where they are not on at
/// all of those and off at Ultra, as the title ships them.
fn full_grids(table: &[u8]) -> Option<Vec<Change>> {
    let switches = |row: usize| (0..3).map(move |i| word(table, row, GiLevels::HALF_GRID + 4 * i));
    let shipped = (0..GiLevels::ULTRA).all(|row| switches(row).all(|on| on == Some(1)))
        && switches(GiLevels::ULTRA).all(|on| on == Some(0));
    shipped.then(|| (0..GiLevels::ULTRA).map(|row| (row * GiLevels::ROW + GiLevels::HALF_GRID, vec![0; 12])).collect())
}

/// Medium's ranges at Ultra; `None` where Ultra's have a length, or another level's have none.
fn ranges(table: &[u8]) -> Option<Vec<Change>> {
    let length = |row: usize, range: usize| {
        let end = |i: usize| word(table, row, range + 4 * i).map(f32::from_bits).filter(|v| v.is_finite());
        Some(end(1)? - end(0)?)
    };
    let every = |rows: std::ops::Range<usize>, is: fn(f32) -> bool| {
        rows.into_iter().all(|row| GiLevels::RANGES.iter().all(|&range| length(row, range).is_some_and(is)))
    };
    let shipped = every(0..GiLevels::ULTRA, |l| l != 0.0) && every(GiLevels::ULTRA..GiLevels::ULTRA + 1, |l| l == 0.0);
    shipped.then(|| {
        GiLevels::RANGES
            .iter()
            .map(|&range| {
                let medium = GiLevels::MEDIUM * GiLevels::ROW + range;
                (GiLevels::ULTRA * GiLevels::ROW + range, table[medium..medium + 16].to_vec())
            })
            .collect()
    })
}

/// Has the title's set-up of its reflections keep their two lists of tiles apart from here on, once.
/// Before the title runs, or on the thread that is about to run the set-up, which no other does.
pub(crate) fn keep_lists_apart(blake3_hex: &str, base: usize) -> Result<(), &'static str> {
    if SETUP.load(Acquire) != 0 {
        return Ok(());
    }
    let lists = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.reflection_lists);
    tile_lists(&lists.ok_or("no tile lists are known for this build")?, base)
}

/// Detours the title's set-up of its reflections.
fn tile_lists(lists: &ReflectionLists, base: usize) -> Result<(), &'static str> {
    let _ = SLOTS.set(lists.slots.map(|(first, second)| (base + first, base + second)));
    let f = &lists.setup;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by
    // the call; the replacement has the function's signature and nobody runs it (the caller).
    match unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, set_up as *const () as usize, &SETUP) } {
        Ok(()) => {
            tracing::info!("hook: the reflections' set-up at title+{:#x} (their two tile lists kept apart behind the full grid)", f.rva);
            Ok(())
        }
        Err(e) => {
            tracing::warn!("hook: the reflections' set-up at title+{:#x} not placed: {e}", f.rva);
            Err("the set-up of the title's reflections could not be hooked")
        }
    }
}

/// In place of the set-up of the reflections' textures and buffers, a callback of the frame reset
/// that the title's start calls once too.
extern "system" fn set_up(reset: *const c_void) {
    // SAFETY: the function as it was, with its argument.
    let original: extern "system" fn(*const c_void) = unsafe { std::mem::transmute(SETUP.load(Acquire)) };
    let Some(slots) = SLOTS.get() else { return original(reset) };
    // SAFETY: aligned pointers in the title's data, `KINDS` at each place (the table is for this
    // image). Nothing draws while the set-up, which writes them itself, runs.
    let at = |address: usize| unsafe { &*(address as *const Slots) };
    let lists = [0, 1].map(|i| (at(slots[i].0), at(slots[i].1), &KEPT[i]));
    let shared = with_own_lists(&lists, || original(reset));
    if shared != 0 {
        tracing::info!(shared, "reflections: the second tile list has slots of its own again");
    }
}

/// Runs `original` with every slot of a second list that holds the first list's object given back
/// what it held before (`kept`), or nothing: the title then makes it an object. One of its own that
/// `original` puts the first list's in place of goes to `kept`. How many slots were shared.
fn with_own_lists(lists: &[(&Slots, &Slots, &Slots)], original: impl FnOnce()) -> usize {
    let each = || {
        lists
            .iter()
            .flat_map(|&(first, second, kept)| first.iter().zip(second).zip(kept).map(|((a, b), own)| (a, b, own)))
    };
    let shares = |a: &AtomicUsize, b: &AtomicUsize| {
        let object = b.load(Relaxed);
        object != 0 && object == a.load(Relaxed)
    };
    let mut shared = 0;
    for (a, b, own) in each() {
        if shares(a, b) {
            b.store(own.swap(0, Relaxed), Relaxed);
            shared += 1;
        }
    }
    let before: Vec<usize> = each().map(|(_, b, _)| b.load(Relaxed)).collect();
    original();
    for ((a, b, own), before) in each().zip(before) {
        if before != 0 && shares(a, b) {
            own.store(before, Relaxed);
        }
    }
    shared
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with the shape of the title's and values of ours.
    fn table() -> Vec<u8> {
        let mut table = vec![0xA5; GiLevels::SIZE];
        for row in 0..=GiLevels::ULTRA {
            let ultra = row == GiLevels::ULTRA;
            let mut put = |at: usize, value: u32| {
                let at = row * GiLevels::ROW + at;
                table[at..at + 4].copy_from_slice(&value.to_le_bytes());
            };
            for i in 0..3 {
                put(GiLevels::HALF_GRID + 4 * i, u32::from(!ultra));
            }
            for range in GiLevels::RANGES {
                let from = row as f32 * 0.125;
                let to = if ultra { from } else { from + 0.25 };
                for (i, v) in [from, to, from, from].into_iter().enumerate() {
                    put(range + 4 * i, v.to_bits());
                }
            }
        }
        table
    }

    fn changed(mut table: Vec<u8>, changes: &[Change]) -> Vec<u8> {
        for (at, new) in changes {
            table[*at..at + new.len()].copy_from_slice(new);
        }
        table
    }

    #[test]
    fn only_reflections_of_half_the_grid_are_enlarged() {
        let (enlarge, was) = (AtomicU8::new(1), AtomicU8::new(0));
        let frame = |half| {
            enlarging(&enlarge, &was, half);
            enlarge.load(Relaxed)
        };
        assert_eq!([true, false, false, true, true].map(frame), [1, 0, 0, 1, 1]);
        // The title's settings turn it on again in between, or have it off themselves.
        frame(false);
        enlarge.store(1, Relaxed);
        assert_eq!([false, true].map(frame), [0, 1]);
        enlarge.store(0, Relaxed);
        assert_eq!([false, true].map(frame), [0, 0]);
    }

    #[test]
    fn the_full_grid_is_the_three_switches_of_each_level_below_ultra() {
        let shipped = table();
        let changes = full_grids(&shipped).expect("as shipped");
        assert_eq!(changes.iter().map(|c| (c.0, c.1.len())).collect::<Vec<_>>(), [(0x20, 12), (0x120, 12), (0x220, 12)]);
        let full = changed(shipped.clone(), &changes);
        for row in 0..=GiLevels::ULTRA {
            assert!((0..3).all(|i| word(&full, row, GiLevels::HALF_GRID + 4 * i) == Some(0)), "level {row}");
        }
        assert_eq!(full_grids(&full), None, "nothing more to change");
        // A level that is not as shipped, or a table cut short: nothing is written.
        for row in 0..=GiLevels::ULTRA {
            let mut other = shipped.clone();
            other[row * GiLevels::ROW + GiLevels::HALF_GRID + 4] ^= 1;
            assert_eq!(full_grids(&other), None, "level {row}");
        }
        assert_eq!(full_grids(&shipped[..GiLevels::SIZE - GiLevels::ROW]), None);
    }

    /// Changed in play, the table is as a start with the option leaves it, and back as it was shipped.
    #[test]
    fn the_grid_changed_in_play_is_the_start_s_and_goes_back() {
        let shipped = table();
        let full = changed(shipped.clone(), &full_grids(&shipped).expect("as shipped"));
        let mut words: Vec<u32> = shipped.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        for _ in 0..2 {
            // SAFETY: a table of ours of that size, on 4 bytes.
            unsafe { switch_grids(words.as_mut_ptr() as usize, true) };
            assert_eq!(bytes(&words), full);
            // SAFETY: as above.
            unsafe { switch_grids(words.as_mut_ptr() as usize, false) };
            assert_eq!(bytes(&words), shipped);
        }
    }

    #[test]
    fn ultra_gets_medium_s_ranges_and_nothing_else_changes() {
        let shipped = table();
        let changes = ranges(&shipped).expect("as shipped");
        let mended = changed(shipped.clone(), &changes);
        for range in GiLevels::RANGES {
            let row = |row: usize| (0..4).map(|i| word(&mended, row, range + 4 * i).unwrap()).collect::<Vec<_>>();
            assert_eq!(row(GiLevels::ULTRA), row(GiLevels::MEDIUM));
        }
        let differ = (0..GiLevels::SIZE).filter(|&at| mended[at] != shipped[at]).map(|at| at / GiLevels::ROW);
        assert!(differ.into_iter().all(|row| row == GiLevels::ULTRA));
        assert_eq!(ranges(&mended), None, "mended once");
        let mut other = shipped.clone();
        let at = GiLevels::RANGES[1] + 4;
        other[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(ranges(&other), None, "a value that is no number");
        // Both in either order.
        assert!(full_grids(&mended).is_some());
        assert!(ranges(&changed(shipped.clone(), &full_grids(&shipped).unwrap())).is_some());
    }

    /// The title's set-up as we know it: a list is made from the object its slot holds, or a new
    /// one; on the full grid the second list's slots get the first's.
    fn title(first: &Slots, second: &Slots, full: bool, next: &AtomicUsize) {
        for (a, b) in first.iter().zip(second) {
            for (slot, wanted) in [(a, true), (b, !full)] {
                if wanted && slot.load(Relaxed) == 0 {
                    slot.store(next.fetch_add(0x10, Relaxed), Relaxed);
                }
            }
            if full {
                b.store(a.load(Relaxed), Relaxed);
            }
        }
    }

    fn slots() -> Slots {
        [const { AtomicUsize::new(0) }; ReflectionLists::KINDS]
    }

    fn values(s: &Slots) -> [usize; ReflectionLists::KINDS] {
        s.each_ref().map(|v| v.load(Relaxed))
    }

    #[test]
    fn without_the_hook_both_lists_stay_one_after_the_full_grid() {
        let (first, second, next) = (slots(), slots(), AtomicUsize::new(0x100));
        title(&first, &second, false, &next);
        assert_ne!(values(&first), values(&second));
        title(&first, &second, true, &next);
        title(&first, &second, false, &next);
        assert_eq!(values(&first), values(&second), "the defect");
    }

    #[test]
    fn the_second_list_keeps_its_own_objects_over_levels_that_share() {
        let (first, second, own, next) = (slots(), slots(), slots(), AtomicUsize::new(0x100));
        let run = |full| with_own_lists(&[(&first, &second, &own)], || title(&first, &second, full, &next));
        assert_eq!(run(false), 0);
        let (a, b) = (values(&first), values(&second));
        for _ in 0..3 {
            assert_eq!(run(true), 0);
            assert_eq!((values(&second), values(&own)), (a, b));
            assert_eq!(run(true), ReflectionLists::KINDS, "another reset on the full grid");
            assert_eq!((values(&second), values(&own)), (a, b));
            assert_eq!(run(false), ReflectionLists::KINDS);
            assert_eq!((values(&first), values(&second), values(&own)), (a, b, [0; ReflectionLists::KINDS]));
        }
        assert_eq!(next.load(Relaxed), 0x100 + 2 * ReflectionLists::KINDS * 0x10, "no object made or lost on the way");
    }

    #[test]
    fn a_start_on_the_full_grid_gets_a_second_list_after_it() {
        let (first, second, own, next) = (slots(), slots(), slots(), AtomicUsize::new(0x100));
        let run = |full| with_own_lists(&[(&first, &second, &own)], || title(&first, &second, full, &next));
        assert_eq!(run(true), 0);
        assert_eq!(run(false), ReflectionLists::KINDS);
        assert!(values(&first).iter().all(|a| !values(&second).contains(a)));
    }

    #[test]
    fn the_places_do_not_overlap() {
        let hooks = leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).expect("the build's entry");
        assert!(hooks.gi_levels.is_some_and(|l| l.table % 16 == 0));
        let lists = hooks.reflection_lists.expect("the build's lists");
        let mut at: Vec<usize> = lists.slots.iter().flat_map(|&(a, b)| [a, b]).collect();
        at.sort_unstable();
        assert!(at.iter().all(|a| a % 8 == 0));
        assert!(at.windows(2).all(|w| w[1] - w[0] >= ReflectionLists::KINDS * 8));
    }
}
