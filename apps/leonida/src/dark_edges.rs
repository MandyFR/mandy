//! The shades the title lays over its whole picture, made to do nothing before it works them out (the
//! `no_vignette` option; `leonida_game::hooks::PictureValues`): the permanent vignette, and the dark
//! top, bottom and sides (the screen gradient).
//!
//! Once a frame the title makes its post-processing settings from the frame's time-of-day values, one
//! `f32` a variable: the hour's, the weather's and the place's. The one call that does it is redirected:
//! the variables of the two shades are given the value that does nothing (the gradient's colours and
//! factors white, which is their default; the vignette's intensity 0) before it, and when it returns
//! they are put back, so nothing else the title does with them changes. No shader is touched: every
//! program of the title that reads a shade reads the same one, the final composites and the grid their
//! local exposure comes from alike, whether translated or hand-written, and no pipeline is made again.
//!
//! With the option the vignettes the title is asked for (by its missions and scripts) are dropped for that
//! call too, and as they were after it: the title is not known to ask for them anew each frame. (Those of
//! aiming and of speed are `hooks.rs` `no_vignette`'s.)
//!
//! Left as they are: the exposure, and the layer's own filters on the finished picture, its vignette
//! among them (`color_vignette`).
//!
//! With the option off nothing is placed. Where this cannot be (another build of the title, code that is
//! not the one expected, `LEONIDA_DARK_EDGES=1`), the permanent vignette is left out of the translation
//! instead ([`install`] says so to `hooks.rs`), and the gradient stays.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::PictureValues;
use leonida_loader::callhook::{self, Regs};

/// The variables made to do nothing: the vignette's intensity, then the gradient's.
const COUNT: usize = 1 + PictureValues::EDGES;

/// The calls (one a frame) between two looks at whether the values found are to be said again, and the most lines of
/// a run: they go by the hour.
const SAY_EVERY: u32 = 900;
const MOST_LINES: u32 = 40;

/// How many vignettes the title can be asked for.
const ASKED: usize = 2 * PictureValues::ASKED;

/// Where the hook is placed: the image, the title's values in it (its array's address) and which are its own to change.
struct Placed {
    base: usize,
    values: usize,
    table: PictureValues,
    /// Whether the vignette goes too, or the gradient alone.
    vignette: bool,
}

static PLACED: OnceLock<Placed> = OnceLock::new();
static RETURN_STUB: AtomicUsize = AtomicUsize::new(0);

/// A call under way: a second one meanwhile goes on untouched.
static UNDER_WAY: AtomicBool = AtomicBool::new(false);
/// Where that call returns to, and the values it found.
static BACK: AtomicU64 = AtomicU64::new(0);
static FOUND: [AtomicU32; COUNT] = [const { AtomicU32::new(0) }; COUNT];

/// The vignettes asked for, as that call found them: whether each is on, and its strength.
static WERE: [(AtomicU64, AtomicU32); ASKED] = [const { (AtomicU64::new(0), AtomicU32::new(0)) }; ASKED];

static CALLS: AtomicU32 = AtomicU32::new(0);
static LINES: AtomicU32 = AtomicU32::new(0);
/// The values last said, as [`FOUND`].
static SAID: [AtomicU32; COUNT] = [const { AtomicU32::new(u32::MAX) }; COUNT];

/// Which variables are given which value: the vignette's intensity 0 (`vignette`), the gradient's 1.
fn neutral(table: &PictureValues, vignette: bool) -> impl Iterator<Item = (usize, f32)> + '_ {
    let first = vignette.then_some((table.vignette, 0.0));
    first.into_iter().chain(table.edges().map(|index| (index, 1.0)))
}

/// One of the title's values, which its own threads may read meanwhile.
///
/// # Safety
/// `values` is the title's array and holds `index`.
unsafe fn value<'a>(values: usize, index: usize) -> &'a AtomicU32 {
    // SAFETY: the caller's array, of aligned f32.
    unsafe { AtomicU32::from_ptr((values as *mut u32).add(index)) }
}

/// Gives each variable its value that does nothing, and keeps in `found` what was there.
///
/// # Safety
/// As [`value`], for every index of `neutral`.
unsafe fn take_out(values: usize, neutral: impl Iterator<Item = (usize, f32)>, found: &[AtomicU32]) {
    for ((index, to), was) in neutral.zip(found) {
        // SAFETY: the caller's promise.
        was.store(unsafe { value(values, index) }.swap(to.to_bits(), Ordering::Relaxed), Ordering::Relaxed);
    }
}

/// Puts back what [`take_out`] found, except where the title has written since.
///
/// # Safety
/// As [`take_out`].
unsafe fn put_back(values: usize, neutral: impl Iterator<Item = (usize, f32)>, found: &[AtomicU32]) {
    for ((index, to), was) in neutral.zip(found) {
        let was = was.load(Ordering::Relaxed);
        // SAFETY: the caller's promise.
        let at = unsafe { value(values, index) };
        let _ = at.compare_exchange(to.to_bits(), was, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// Leaves each vignette asked for as an empty one, not on and of no strength, and keeps in `were` what it was.
///
/// # Safety
/// `base` is the image `table` is of, or as much of ours laid out as it is.
unsafe fn drop_asked(base: usize, table: &PictureValues, were: &[(AtomicU64, AtomicU32); ASKED]) {
    for ((on, strength), was) in table.asked_for().zip(were) {
        // SAFETY: the caller's tables, whose fields are aligned.
        let (on, strength) = unsafe { (AtomicU64::from_ptr((base + on) as *mut u64), AtomicU32::from_ptr((base + strength) as *mut u32)) };
        was.0.store(on.swap(0, Ordering::Relaxed), Ordering::Relaxed);
        was.1.store(strength.swap(0, Ordering::Relaxed), Ordering::Relaxed);
    }
}

/// Each vignette asked for as [`drop_asked`] found it, except where the title has written since.
///
/// # Safety
/// As [`drop_asked`].
unsafe fn put_asked_back(base: usize, table: &PictureValues, were: &[(AtomicU64, AtomicU32); ASKED]) {
    for ((on, strength), was) in table.asked_for().zip(were) {
        // SAFETY: as above.
        let (on, strength) = unsafe { (AtomicU64::from_ptr((base + on) as *mut u64), AtomicU32::from_ptr((base + strength) as *mut u32)) };
        let _ = on.compare_exchange(0, was.0.load(Ordering::Relaxed), Ordering::Relaxed, Ordering::Relaxed);
        let _ = strength.compare_exchange(0, was.1.load(Ordering::Relaxed), Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// Before the title makes its settings: the shades' values made to do nothing.
unsafe extern "C" fn building(regs: *mut Regs) {
    let stub = RETURN_STUB.load(Ordering::Acquire);
    let Some(placed) = PLACED.get() else { return };
    if stub == 0 || UNDER_WAY.swap(true, Ordering::Acquire) {
        return;
    }
    // SAFETY: the title's array, of the build `install` checked; `regs` is the thunk's saved registers, whose return
    // may be replaced with a stub of ours.
    unsafe {
        take_out(placed.values, neutral(&placed.table, placed.vignette), &FOUND);
        if placed.vignette {
            drop_asked(placed.base, &placed.table, &WERE);
        }
        BACK.store((*regs).ret, Ordering::Relaxed);
        (*regs).ret = stub as u64;
    }
}

/// It has: the title's values back, and on to its caller.
unsafe extern "C" fn built(_rax: u64, back_to: *mut u64) {
    if let Some(placed) = PLACED.get() {
        // SAFETY: as `building`, whose call this is the end of.
        unsafe {
            put_back(placed.values, neutral(&placed.table, placed.vignette), &FOUND);
            if placed.vignette {
                put_asked_back(placed.base, &placed.table, &WERE);
            }
        }
        let asked = WERE.iter().filter(|was| was.0.load(Ordering::Relaxed) != 0).count();
        if let Some(line) = due(CALLS.fetch_add(1, Ordering::Relaxed), &FOUND, &SAID, placed.vignette)
            && LINES.fetch_add(1, Ordering::Relaxed) < MOST_LINES
        {
            tracing::info!("{line}; vignettes asked for: {asked}");
        }
    }
    // SAFETY: the stub's slot for the return address.
    unsafe { *back_to = BACK.load(Ordering::Relaxed) };
    UNDER_WAY.store(false, Ordering::Release);
}

/// The line for call `call` (0 the first): the values found, at the first call, then where one is another than the
/// last line's by a twentieth or more.
fn due(call: u32, found: &[AtomicU32; COUNT], said: &[AtomicU32; COUNT], vignette: bool) -> Option<String> {
    if !call.is_multiple_of(SAY_EVERY) {
        return None;
    }
    let of = |values: &[AtomicU32; COUNT]| values.each_ref().map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
    let (now, before) = (of(found), of(said));
    // (what was never said is not a number)
    if now.iter().zip(&before).all(|(a, b)| (a - b).abs() < 0.05) {
        return None;
    }
    for (said, found) in said.iter().zip(found) {
        said.store(found.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    Some(line_of(&now, vignette))
}

/// The values the title had, by name; 1 everywhere is no shade.
fn line_of(found: &[f32; COUNT], vignette: bool) -> String {
    let (intensity, edges) = if vignette { (Some(found[0]), &found[1..]) } else { (None, &found[..PictureValues::EDGES]) };
    let rgb = |at: usize| format!("{:.2} {:.2} {:.2}", edges[at], edges[at + 1], edges[at + 2]);
    let list = |at: usize| edges[at..at + 6].iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>().join(" ");
    format!(
        "no_vignette: made to do nothing, the title had: vignette {}; top {}, middle {}, bottom {} (factors {}); left {}, \
         centre {}, right {} (factors {})",
        intensity.map_or_else(|| "kept".to_owned(), |v| format!("{v:.2}")),
        rgb(0),
        rgb(3),
        rgb(6),
        list(9),
        rgb(15),
        rgb(18),
        rgb(21),
        list(24),
    )
}

/// What is to be placed, by the option (`no_vignette`) and `LEONIDA_DARK_EDGES` (`asked`): nothing (`None`), or the
/// hook, for the gradient alone or the vignette too. The variable's `1` keeps the title's shades, its `0` takes the
/// gradient out without the option.
fn wanted(option: bool, asked: Option<&str>) -> Option<bool> {
    match asked.map(str::trim) {
        Some("1" | "on" | "true" | "yes") => None,
        Some("0" | "off" | "false" | "no") => Some(option),
        _ => option.then_some(true),
    }
}

/// Places the hook in the image at `base`, if it is wanted ([`wanted`], `option` being `no_vignette`'s) and there is
/// a table for its build whose every place is as it says. Whether the permanent vignette goes by it. Call before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize, option: bool) -> bool {
    let Some(vignette) = wanted(option, std::env::var("LEONIDA_DARK_EDGES").ok().as_deref()) else {
        return false;
    };
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.picture_values) else {
        tracing::warn!("hook: none for this build (the picture's dark edges): they stay");
        return false;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; reads of its code and data at the
    // table's offsets, which lie inside it.
    let read = |at: usize, len: usize| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }.to_vec();
    if let Some(why) = table.mismatch(read, crate::game_actions::joaat) {
        tracing::warn!("hook: the picture's dark edges kept: {why}");
        return false;
    }
    match place(base, table, vignette) {
        Ok(()) => {
            tracing::info!(
                vignette,
                "hook: the picture's dark top, bottom and sides made to do nothing (no_vignette, LEONIDA_DARK_EDGES), \
                 and the permanent vignette with the option: title+{:#x}",
                table.build_call
            );
            vignette
        }
        Err(e) => {
            tracing::warn!("hook: the picture's dark edges kept: {e:#}");
            false
        }
    }
}

fn place(base: usize, table: PictureValues, vignette: bool) -> anyhow::Result<()> {
    let stub = callhook::after_stub(built)?;
    let _ = PLACED.set(Placed { base, values: base + table.values, table, vignette });
    // SAFETY: the table is for this exact image, mapped at `base`, and no title code runs yet; the bytes are checked to
    // be that call first.
    unsafe { callhook::redirect_call(base + table.build_call, base + table.builder, building) }?;
    RETURN_STUB.store(stub, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> PictureValues {
        leonida_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.picture_values)
            .expect("the build's entry")
    }

    /// An array that holds every index named, each value its own.
    fn values() -> Vec<f32> {
        (0..0x580).map(|i| i as f32 * 0.25 + 3.0).collect()
    }

    fn kept() -> [AtomicU32; COUNT] {
        [const { AtomicU32::new(0) }; COUNT]
    }

    #[test]
    fn only_the_shades_values_change_and_all_come_back() {
        let table = table();
        for (vignette, count) in [(true, COUNT), (false, COUNT - 1)] {
            let before = values();
            let (mut now, found) = (before.clone(), kept());
            let at = now.as_mut_ptr() as usize;
            // SAFETY: an array holding every index named.
            unsafe { take_out(at, neutral(&table, vignette), &found) };
            let changed: Vec<usize> = (0..now.len()).filter(|&i| now[i] != before[i]).collect();
            assert_eq!(changed.len(), count);
            assert_eq!(changed.contains(&table.vignette), vignette);
            for i in changed {
                assert_eq!(now[i], if i == table.vignette { 0.0 } else { 1.0 });
            }
            // SAFETY: as above.
            unsafe { put_back(at, neutral(&table, vignette), &found) };
            assert_eq!(now, before);
        }
    }

    #[test]
    fn a_value_the_title_writes_meanwhile_is_not_undone() {
        let table = table();
        let (mut now, found) = (values(), kept());
        let at = now.as_mut_ptr() as usize;
        let index = table.edges().next().unwrap();
        // SAFETY: an array holding every index named.
        unsafe {
            take_out(at, neutral(&table, true), &found);
            value(at, index).store(0.4f32.to_bits(), Ordering::Relaxed);
            put_back(at, neutral(&table, true), &found);
        }
        assert_eq!(now[index], 0.4);
        assert_eq!(now[table.vignette], values()[table.vignette]);
    }

    /// The table's places of the vignettes asked for, in memory of ours: what is left of the image before them is not
    /// touched, so its address is enough.
    fn asked_tables() -> (Vec<u64>, usize, PictureValues) {
        let mut table = table();
        table.asked = [0, table.asked[1] - table.asked[0]];
        let mut memory: Vec<u64> = (0..((table.asked[1] + 0x110) / 8) as u64).map(|i| i * 0x0101_0101 + 7).collect();
        let base = memory.as_mut_ptr() as usize;
        (memory, base, table)
    }

    #[test]
    fn the_vignettes_asked_for_are_dropped_and_come_back_as_they_were() {
        let (memory, base, table) = asked_tables();
        let before = memory.clone();
        let were = [const { (AtomicU64::new(0), AtomicU32::new(0)) }; ASKED];
        // SAFETY: memory of ours laid out as the title's.
        unsafe { drop_asked(base, &table, &were) };
        let changed: Vec<usize> = (0..memory.len()).filter(|&i| memory[i] != before[i]).map(|i| i * 8).collect();
        let places: Vec<usize> = table.asked_for().flat_map(|(on, strength)| [on, strength]).collect();
        assert_eq!(places.len(), 2 * ASKED);
        assert_eq!(changed, places, "each one's switch and strength alone");
        for (on, strength) in table.asked_for() {
            assert_eq!(memory[on / 8], 0);
            // (what lies beside the strength, in the same eight bytes, stays)
            assert_eq!(memory[strength / 8], before[strength / 8] >> 32 << 32);
        }
        // One the title asks for meanwhile is not undone.
        let (on, _) = table.asked_for().nth(5).unwrap();
        // SAFETY: as above.
        unsafe {
            AtomicU64::from_ptr((base + on) as *mut u64).store(42, Ordering::Relaxed);
            put_asked_back(base, &table, &were);
        }
        let differ: Vec<usize> = (0..memory.len()).filter(|&i| memory[i] != before[i]).collect();
        assert_eq!(differ, [on / 8]);
        assert_eq!(memory[on / 8], 42);
    }

    #[test]
    fn nothing_is_placed_without_the_option_or_the_switch() {
        assert_eq!(wanted(false, None), None);
        assert_eq!(wanted(false, Some("1")), None);
        assert_eq!(wanted(true, None), Some(true));
        assert_eq!(wanted(true, Some("")), Some(true));
        // The switch: the title's shades kept in spite of the option, or its gradient gone without it.
        assert_eq!(wanted(true, Some("1")), None);
        assert_eq!(wanted(true, Some("0")), Some(true));
        assert_eq!(wanted(false, Some("0")), Some(false));
        // Another build of the title: not placed, whatever is asked.
        assert!(!install("00", 0, false));
    }

    #[test]
    fn the_values_found_are_said_at_first_and_when_they_change() {
        let (found, said) = (kept(), kept());
        said.iter().for_each(|v| v.store(u32::MAX, Ordering::Relaxed));
        found.iter().for_each(|v| v.store(1f32.to_bits(), Ordering::Relaxed));
        found[1].store(0.1f32.to_bits(), Ordering::Relaxed);
        let line = due(0, &found, &said, true).expect("the first call");
        assert!(line.contains("vignette 1.00; top 0.10 1.00 1.00, middle 1.00 1.00 1.00"), "{line}");
        assert_eq!(due(SAY_EVERY, &found, &said, true), None, "nothing new");
        found[24].store(0.3f32.to_bits(), Ordering::Relaxed);
        assert_eq!(due(SAY_EVERY + 1, &found, &said, true), None, "not at every call");
        let line = due(2 * SAY_EVERY, &found, &said, true).expect("another value");
        assert!(line.contains("right 1.00 1.00 0.30"), "{line}");
        // Without the vignette the gradient's values come first.
        let mut edges = [1.0; COUNT];
        edges[0] = 0.2;
        assert!(line_of(&edges, false).contains("vignette kept; top 0.20 1.00 1.00"));
    }

    /// The hook itself, on a call of ours: the function sees the shades out, its caller gets its answer, and the
    /// values are back after it.
    #[test]
    fn the_call_sees_the_shades_out_and_returns_as_it_would() {
        static SEEN: AtomicU32 = AtomicU32::new(0);
        static AT: AtomicUsize = AtomicUsize::new(0);
        extern "C" fn builder(a: u64) -> u64 {
            // SAFETY: the array below.
            SEEN.store(unsafe { value(AT.load(Ordering::Relaxed), table().vignette) }.load(Ordering::Relaxed), Ordering::Relaxed);
            a + 1
        }
        let before = values();
        let mut now = before.clone();
        AT.store(now.as_mut_ptr() as usize, Ordering::Relaxed);
        RETURN_STUB.store(callhook::after_stub(built).unwrap(), Ordering::Release);
        let (memory, base, tables) = asked_tables();
        let asked = memory.clone();
        assert!(PLACED.set(Placed { base, values: now.as_mut_ptr() as usize, table: tables, vignette: true }).is_ok());
        // (what the thunk does around the function, by hand: the routine before, the function, the routine after)
        let mut regs = Regs { r11: 0, r10: 0, r9: 0, r8: 0, rdx: 0, rcx: 0, rax: 0, flags: 0, ret: 0x1234 };
        // SAFETY: registers and a slot of ours.
        let (answer, back) = unsafe {
            building(&mut regs);
            assert_eq!(regs.ret, RETURN_STUB.load(Ordering::Acquire) as u64);
            // A second call meanwhile goes on untouched.
            let mut other = Regs { ret: 0x5678, ..regs };
            building(&mut other);
            assert_eq!(other.ret, 0x5678);
            let answer = builder(7);
            let mut back = 0;
            built(answer, &mut back);
            (answer, back)
        };
        assert_eq!((answer, back), (8, 0x1234));
        assert_eq!(f32::from_bits(SEEN.load(Ordering::Relaxed)), 0.0);
        assert_eq!(now, before);
        assert_eq!(memory, asked);
        assert!(!UNDER_WAY.load(Ordering::Relaxed));
    }
}
