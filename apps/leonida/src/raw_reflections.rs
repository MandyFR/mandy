//! The title's side of the raw reflections (`leonida_gpu::rr::raw`, `LEONIDA_RR_RAW_REFLECTIONS`):
//! what it is to do with its ray-traced reflections while they go to Ray Reconstruction as their rays
//! gave them.
//!
//! - **Before the title runs, or at a frame reset** ([`grid`]): the three switches of the half grid in
//!   the title's table of lighting levels go off at every level, as Ultra has them, before the title
//!   reads them, or have what they had again. Back on the half grid the title finds one list of tiles
//!   where it needs two: the set-up of its reflections goes through
//!   `crate::gi_levels::keep_lists_apart` from the first time on.
//! - **As a frame begins** ([`frame`]): no upscale, no spatial filter, a history that is cut, each a
//!   global the frame reads. A cut has the title trust the screen for no hit of a ray, and then for more
//!   of them over eight frames; cut at every frame it never would, so it is told to at once, by a global
//!   too. With `LEONIDA_RR_RAW_ON_SCREEN=0` it never does, nor do rays of the opaque scene look there
//!   first, the one choice that is in the title's code (three bytes, exchanged in one stroke).
//!
//! Nothing is read or written before the first of the two is called, which only happens with the
//! option on and Ray Reconstruction running. Every instruction of the title's this goes by is compared
//! first ([`install`]); where one is another, nothing is ever written and the reason is in the log.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use leonida_game::hooks::GiLevels;
use leonida_game::raw_reflections::RawReflections;

/// The image and what is known of it.
struct Known {
    hash: String,
    base: usize,
    build: &'static RawReflections,
    levels: GiLevels,
}

static KNOWN: OnceLock<Known> = OnceLock::new();

/// Tells the layer what is known of the image at `base`, and, where the option is on at the start,
/// has the shaders ready for it. Call before the title runs and before the first translation, after
/// the settings are loaded.
pub fn install(blake3_hex: &str, base: usize) {
    leonida_gpu::rr::raw::provide(known(blake3_hex, base).map(|known| {
        let _ = KNOWN.set(known);
        leonida_gpu::rr::raw::Title { grid, frame }
    }));
    // (Ray Reconstruction is for NVIDIA's cards: the shaders of any other stay as they are.)
    let nvidia = leonida_hle::settings::recommend::hardware().vendor == leonida_gpu::hwinfo::Vendor::Nvidia;
    use leonida_shader::emit::raw_reflections;
    let raw = nvidia && leonida_hle::settings::raw_reflections();
    // (The full grid of the title's own reflections has a ray for every pixel as well, `crate::gi_levels`.)
    let full = leonida_hle::settings::full_reflections() || std::env::var("LEONIDA_RT_GI_ULTRA").is_ok_and(|v| v.trim() == "1");
    let output = leonida_core::NATIVE_OUTPUT.get().map_or([0; 2], |&(w, h)| [w, h]);
    if counts_whole(nvidia, raw || full, output) {
        raw_reflections::count_places_whole();
        if !raw {
            tracing::info!(?output, "reflections on the full grid: the places of a pixel's words are counted in whole numbers");
        }
    }
    if !raw {
        return;
    }
    raw_reflections::ask_from_the_start();
    let (aside, whole) = leonida_hle::modules::d3d12x::shader_replace::raw_reflections_change();
    tracing::info!(
        set_aside = %aside.join(" "),
        whole_places = raw_reflections::places_whole().then_some(whole),
        "raw reflections: asked for at the start"
    );
    // (No reset can be asked of a title that is still starting: its first set-up has the full grid.)
    leonida_gpu::rr::raw::from_the_start();
}

/// Whether the reflections' programs count the places of a pixel's words in whole numbers from the start: with a ray for
/// `every_pixel`, on an `output` that has more pixels than a float counts (`leonida_shader::emit::raw_reflections`). On
/// NVIDIA's cards alone: the hand-written ones of these programs have that build for no other, and those that write the
/// words and those that read them have to change together.
fn counts_whole(nvidia: bool, every_pixel: bool, output: [u32; 2]) -> bool {
    nvidia && every_pixel && leonida_shader::emit::raw_reflections::uncounted(output)
}

/// The image's own, or why it is not one that is known.
fn known(blake3_hex: &str, base: usize) -> Result<Known, &'static str> {
    let build = leonida_game::raw_reflections::raw_reflections(blake3_hex);
    let levels = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.gi_levels);
    let (build, levels) = build.zip(levels).ok_or("not known for this build of the game")?;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; reads of its code at the
    // table's offsets, which lie inside it.
    let read = |at: usize, len: usize| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }.to_vec();
    if let Some(at) = build.mismatch(read) {
        tracing::warn!("raw reflections: other code than known at title+{at:#x}: nothing of the title's is written");
        return Err("the game's code is not as known");
    }
    Ok(Known { hash: blake3_hex.to_owned(), base, build, levels })
}

/// The switches of the half grid of the levels of the table at `table`.
///
/// # Safety
/// `table` is the title's in its mapped image, whole; whoever else reads or writes it does so a dword
/// or a byte at a time.
unsafe fn switches<'a>(table: usize) -> [&'a AtomicU32; SWITCHES] {
    std::array::from_fn(|i| {
        let at = table + i / 3 * GiLevels::ROW + GiLevels::HALF_GRID + i % 3 * 4;
        // SAFETY: the caller's table, aligned as its dwords are.
        unsafe { &*(at as *const AtomicU32) }
    })
}

const SWITCHES: usize = (GiLevels::ULTRA + 1) * 3;
/// What they held before [`grid`] set them.
static HELD: Mutex<Option<[u32; SWITCHES]>> = Mutex::new(None);

/// Before the title runs or at its frame reset, before it reads the table: its reflections on every
/// pixel from here on (`full`), or as they were.
fn grid(full: bool) -> Result<(), &'static str> {
    let known = KNOWN.get().ok_or("the title's side is not known")?;
    if full {
        // (The set-up that follows is the first with one list where there were two.)
        crate::gi_levels::keep_lists_apart(&known.hash, known.base)?;
    }
    // SAFETY: the table is for this exact image (its hash), whose set-up on this thread is about to
    // read it, or which does not run yet.
    let switches = unsafe { switches(known.base + known.levels.table) };
    set_switches(&switches, &mut HELD.lock().unwrap_or_else(|e| e.into_inner()), full)?;
    // (Four times the groups for the passes that go by the screen's tiles, as with the full grid of F1.)
    leonida_gpu::indirect::grid_held(full);
    Ok(())
}

/// F1 has another grid for the levels below Ultra (`crate::gi_levels`). While the raw reflections hold the table at the full
/// one, that is what they give back and the table is left; whether they do.
pub fn held_grid(full: bool) -> bool {
    given_back(&mut HELD.lock().unwrap_or_else(|e| e.into_inner()), full)
}

/// [`held_grid`] on what is `held`.
fn given_back(held: &mut Option<[u32; SWITCHES]>, full: bool) -> bool {
    let Some(held) = held else { return false };
    held[..GiLevels::ULTRA * 3].fill(u32::from(!full));
    true
}

/// [`grid`] on `switches`, with what they `held`.
fn set_switches(switches: &[&AtomicU32; SWITCHES], held: &mut Option<[u32; SWITCHES]>, full: bool) -> Result<(), &'static str> {
    if full {
        let now = switches.map(|s| s.load(Relaxed));
        if now.iter().any(|&on| on > 1) {
            return Err("the title's table of lighting levels is not as known");
        }
        if held.is_none() {
            *held = Some(now);
        }
        switches.iter().for_each(|s| s.store(0, Relaxed));
    } else if let Some(were) = held.take() {
        switches.iter().zip(were).for_each(|(s, were)| s.store(were, Relaxed));
    }
    Ok(())
}

/// The title's globals a frame goes by.
struct Globals<'a> {
    upscale: &'a AtomicU8,
    blur: &'a AtomicU32,
    cut: &'a AtomicU8,
    trust: &'a AtomicU32,
}

/// What the upscale, the filter and the trust in the screen had before they were held; 0: nothing to give
/// back.
struct Were {
    upscale: AtomicU8,
    blur: AtomicU32,
    trust: AtomicU32,
}

impl Were {
    const fn nothing() -> Self {
        Self { upscale: AtomicU8::new(0), blur: AtomicU32::new(0), trust: AtomicU32::new(0) }
    }
}

static WERE: Were = Were::nothing();

/// As the title's render thread begins a frame: raw, or the title's own; with `screen`, its choice of
/// hits on the screen stands in either, and a raw frame lights what the screen shows as the picture is.
fn frame(raw: bool, screen: bool) {
    let Some(known) = KNOWN.get() else { return };
    let at = |rva: usize| known.base + rva;
    // SAFETY: globals of this exact image (its hash), aligned, which the title reads and writes whole.
    let globals = unsafe {
        Globals {
            upscale: &*(at(known.build.upscale) as *const AtomicU8),
            blur: &*(at(known.build.blur) as *const AtomicU32),
            cut: &*(at(known.build.cut) as *const AtomicU8),
            trust: &*(at(known.build.trust) as *const AtomicU32),
        }
    };
    set_globals(&globals, &WERE, raw, screen);
    on_screen(known, !raw || screen);
}

/// [`frame`] on `globals`, with what they `were`.
fn set_globals(globals: &Globals<'_>, were: &Were, raw: bool, screen: bool) {
    if raw {
        // (The title may have set either anew since: a frame reset, its settings.)
        let now = globals.upscale.swap(0, Relaxed);
        if now != 0 {
            were.upscale.store(now, Relaxed);
        }
        let now = globals.blur.swap(0, Relaxed);
        if now != 0 {
            were.blur.store(now, Relaxed);
        }
    } else {
        let (upscale, blur) = (were.upscale.swap(0, Relaxed), were.blur.swap(0, Relaxed));
        if upscale != 0 {
            let _ = globals.upscale.compare_exchange(0, upscale, Relaxed, Relaxed);
        }
        if blur != 0 {
            let _ = globals.blur.compare_exchange(0, blur, Relaxed, Relaxed);
        }
    }
    let at_once = RawReflections::TRUST_AT_ONCE.to_bits();
    if raw && screen {
        let now = globals.trust.swap(at_once, Relaxed);
        if now != at_once {
            were.trust.store(now, Relaxed);
        }
    } else {
        let trust = were.trust.swap(0, Relaxed);
        if trust != 0 {
            let _ = globals.trust.compare_exchange(at_once, trust, Relaxed, Relaxed);
        }
    }
    // (Behind the last raw frame too: what it left in the history is no average.)
    globals.cut.store(1, Relaxed);
}

/// Whether rays look for their hits on the screen first, as the title decides (`titles`), or never.
fn on_screen(known: &Known, titles: bool) {
    /// The title's three bytes while ours stand there; none while they do. A failure is said once, and
    /// leaves the title's: their hits come from the picture then, and are a frame old.
    static OURS: Mutex<Option<[u8; 3]>> = Mutex::new(None);
    let mut ours = OURS.lock().unwrap_or_else(|e| e.into_inner());
    if ours.is_none() == titles {
        return;
    }
    let target = known.base + known.build.on_screen.rva;
    let new = RawReflections::NOT_ON_SCREEN;
    // SAFETY: the title's mapped code: one whole instruction of three bytes that no branch enters but
    // at the first (compared at the start), made another that sets the same register, and back.
    let written = unsafe {
        match *ours {
            Some(was) => leonida_loader::patch_live(target, &new, &was).map(|()| None),
            None => {
                let was: [u8; 3] = std::ptr::read_volatile(target as *const [u8; 3]);
                if !known.build.on_screen.code.is(&was) {
                    return;
                }
                leonida_loader::patch_live(target, &was, &new).map(|()| Some(was))
            }
        }
    };
    match written {
        Ok(now) => *ours = now,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("raw reflections: hits on the screen stay as they are: {e} (said once)"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The full grid of the title's own reflections at 3840x2160 needs it as the raw ones do; a grid of a quarter of the
    /// pixels does not, nor does a smaller display, and nobody else's programs are made again.
    #[test]
    fn the_places_are_counted_whole_where_a_float_does_not_hold_them() {
        assert!(counts_whole(true, true, [3840, 2160]));
        assert!(!counts_whole(true, false, [3840, 2160]), "a quarter of the pixels");
        assert!(!counts_whole(true, true, [2560, 1440]) && !counts_whole(true, true, [0, 0]));
        assert!(!counts_whole(false, true, [3840, 2160]), "no such build for this card");
    }

    #[test]
    fn the_grid_goes_full_and_comes_back_as_it_was() {
        // (Ultra has the full grid, and `LEONIDA_FULL_REFLECTIONS` gives it to a level.)
        let shipped: [u32; SWITCHES] = std::array::from_fn(|i| u32::from(i < 9 && i != 4));
        let table: [AtomicU32; SWITCHES] = shipped.map(AtomicU32::new);
        let switches: [&AtomicU32; SWITCHES] = std::array::from_fn(|i| &table[i]);
        let now = || switches.map(|s| s.load(Relaxed));
        let mut held = None;
        assert!(set_switches(&switches, &mut held, false).is_ok() && now() == shipped, "nothing to give back");
        for _ in 0..2 {
            // (Asked twice in a row, what is kept is the title's still.)
            set_switches(&switches, &mut held, true).unwrap();
            set_switches(&switches, &mut held, true).unwrap();
            assert_eq!(now(), [0; SWITCHES]);
            set_switches(&switches, &mut held, false).unwrap();
            assert_eq!(now(), shipped);
        }
        // F1's own full grid, asked for and given up meanwhile: the table stays whole, and what comes back is F1's last word.
        assert!(!given_back(&mut held, true), "nothing is held: the table is F1's to write");
        set_switches(&switches, &mut held, true).unwrap();
        for full in [true, false, true] {
            assert!(given_back(&mut held, full));
            assert_eq!(now(), [0; SWITCHES]);
        }
        set_switches(&switches, &mut held, false).unwrap();
        assert_eq!(now(), std::array::from_fn(|i| if i < GiLevels::ULTRA * 3 { 0 } else { shipped[i] }));
        // A table that is no table of switches is left alone.
        table[0].store(1, Relaxed);
        table[2].store(0x3F80_0000, Relaxed);
        assert!(set_switches(&switches, &mut held, true).is_err() && held.is_none());
        assert_eq!(table[0].load(Relaxed), 1);
    }

    #[test]
    fn the_switches_are_those_of_the_table_s_levels() {
        let mut table = vec![0u32; GiLevels::SIZE / 4];
        for row in 0..=GiLevels::ULTRA {
            for i in 0..3 {
                table[(row * GiLevels::ROW + GiLevels::HALF_GRID) / 4 + i] = (row * 3 + i) as u32 + 1;
            }
        }
        // SAFETY: a table of ours, as long as the title's.
        let switches = unsafe { switches(table.as_ptr() as usize) };
        assert_eq!(switches.map(|s| s.load(Relaxed)), std::array::from_fn(|i| i as u32 + 1));
    }

    #[test]
    fn a_frame_s_globals_are_held_at_nothing_and_given_back() {
        let (upscale, blur, cut) = (AtomicU8::new(1), AtomicU32::new(4), AtomicU8::new(0));
        let trust = AtomicU32::new(8f32.to_bits());
        let globals = Globals { upscale: &upscale, blur: &blur, cut: &cut, trust: &trust };
        let were = &Were::nothing();
        let set_globals = |globals: &Globals<'_>, were: &Were, raw: bool| set_globals(globals, were, raw, true);
        let now = || (upscale.load(Relaxed), blur.load(Relaxed), cut.swap(0, Relaxed));
        for _ in 0..3 {
            set_globals(&globals, were, true);
            assert_eq!(now(), (0, 0, 1), "at every frame");
        }
        // The title's reset sets the filter anew, for another level.
        blur.store(2, Relaxed);
        set_globals(&globals, were, true);
        assert_eq!(now(), (0, 0, 1));
        set_globals(&globals, were, false);
        assert_eq!(now(), (1, 2, 1));
        // Nothing was held: what the title has stands.
        upscale.store(0, Relaxed);
        set_globals(&globals, were, false);
        assert_eq!(now(), (0, 2, 1));
        // What the title set itself meanwhile is not written over.
        set_globals(&globals, were, true);
        blur.store(7, Relaxed);
        set_globals(&globals, were, false);
        assert_eq!(now(), (0, 7, 1));
    }

    /// The title gives up the screen at a cut and takes it back over eight frames. Cut at every frame it had it for none:
    /// a hoarding lit by its lamps was black in a puddle, though the picture showed it lit.
    #[test]
    fn a_history_cut_at_every_frame_leaves_the_screen_trusted() {
        // What the title makes of it, frame after frame (`RawReflections::trust`).
        fn share(since: &mut f32, cut: bool, trust: &AtomicU32) -> f32 {
            let length = f32::from_bits(trust.load(Relaxed));
            let frames = if cut { 0.0 } else { *since };
            let frames = if frames < length { frames } else { length };
            *since = frames + 1.0;
            (frames / length).clamp(0.0, 1.0)
        }
        let (upscale, blur, cut) = (AtomicU8::new(1), AtomicU32::new(4), AtomicU8::new(0));
        let trust = AtomicU32::new(8f32.to_bits());
        let globals = Globals { upscale: &upscale, blur: &blur, cut: &cut, trust: &trust };
        let were = Were::nothing();
        let mut since = 20.0;
        let mut frame = |raw: bool, screen: bool| {
            set_globals(&globals, &were, raw, screen);
            // (The title clears the cut as it goes by it.)
            share(&mut since, cut.swap(0, Relaxed) != 0, &trust)
        };
        for _ in 0..3 {
            assert_eq!(frame(true, true), 1.0, "at the first raw frame as at every other");
        }
        // Rays alone, on request: the title's own number, and so none behind the cut.
        for _ in 0..3 {
            assert_eq!(frame(true, false), 0.0);
            assert_eq!(trust.load(Relaxed), 8f32.to_bits());
        }
        // A number the title takes from its settings meanwhile is the one that comes back.
        assert_eq!(frame(true, true), 1.0);
        trust.store(4f32.to_bits(), Relaxed);
        assert_eq!(frame(true, true), 1.0);
        frame(false, true);
        assert_eq!(trust.load(Relaxed), 4f32.to_bits());
        // Nothing is held: nothing is written.
        trust.store(6f32.to_bits(), Relaxed);
        frame(false, false);
        assert_eq!(trust.load(Relaxed), 6f32.to_bits());
    }

    #[test]
    fn another_build_has_no_side() {
        assert_eq!(known(&"0".repeat(64), 0).err(), Some("not known for this build of the game"));
    }

    /// The choice in the title's code, on memory of ours with the player's own three bytes in it; skipped
    /// without `LEONIDA_GAME_DIR`. No byte of it is said.
    #[test]
    fn the_choice_in_the_code_goes_and_comes_back() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let build = leonida_game::raw_reflections::raw_reflections("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .expect("the build");
        let was = leonida_core::title_code::in_file(&file, build.on_screen.rva, 3).expect("the code").to_vec();
        #[repr(align(4096))]
        struct Page([u8; 4096]);
        let mut page = Box::new(Page([0x90; 4096]));
        let within = build.on_screen.rva % 4096;
        page.0[within..within + 3].copy_from_slice(&was);
        let page = Box::leak(page);
        let base = (page.0.as_ptr() as usize + within).wrapping_sub(build.on_screen.rva);
        let levels = leonida_game::hooks::hooks(build.blake3).and_then(|h| h.gi_levels).expect("the levels");
        let known = Known { hash: String::new(), base, build, levels };
        // SAFETY: the page above.
        let now = || unsafe { std::ptr::read_volatile((page.0.as_ptr() as usize + within) as *const [u8; 3]) };
        on_screen(&known, true);
        assert!(now()[..] == was[..], "nothing was asked for");
        for _ in 0..2 {
            on_screen(&known, false);
            on_screen(&known, false);
            assert_eq!(now(), RawReflections::NOT_ON_SCREEN);
            on_screen(&known, true);
            assert!(now()[..] == was[..], "as the title has them");
        }
    }
}
