//! The engine's own work on mirrored light, which would take from Ray Reconstruction what it is to see: off while that makes the pictures, and back
//! when it does not, for whatever reason. Only a start with it chosen prepares that.
//!
//! * Its two **filters** follow two values. The engine writes them when it reads its settings; those writes go to memory of ours instead
//!   ([`KeptValue`]), so that what it wants is known, and the value its frames read is ours to set.
//! * What it keeps of **earlier frames**: one instruction, which lies in eight bytes that are written at once.
//! * What the **screen** shows stays: rays look there first, and a point they hit in the scene is lit as the picture is where the screen has it. A lit sign is
//!   bright in the picture alone, so without the screen it was missing in the puddle before it. The engine trusts the screen for more of the points with
//!   each frame of the eight behind a cut; with nothing of earlier frames it never would, so it is told to at once ([`trust`]).
//!   `LEONIDA_NATIVE_RR_SCREEN_RAYS=0`: neither, as it was. (From the usual engine's `raw_reflections.rs`.)
//! * **A ray for each pixel**: numbers of its presets, which it reads when it likes. They stay until the game ends.
//!
//! The change is made where the engine ended a frame ([`frame`]). (Classic never puts any of it back.)
use std::sync::OnceLock;

use leonida_native_game::{CodePatch, KeptValue, KnownBuild, NOT_ON_SCREEN, TRUST_AT_ONCE};

use super::*;

/// How it stands: 0, nobody has touched them; or they are off, they could not be prepared, they are back.
static NOW: AtomicU8 = AtomicU8::new(0);
pub(super) const OFF: u8 = 1;
pub(super) const STAY: u8 = 2;
pub(super) const BACK: u8 = 3;
/// Frames since a picture was made with it, or since the player asked.
static UNUSED: AtomicU32 = AtomicU32::new(0);
/// After so many without one the engine has its filters back.
const PATIENCE: u32 = 300;

/// A value of the engine's, and where its own writes go.
struct Value {
    value: usize,
    ours: usize,
    bytes: usize,
    /// The instructions that were aimed anew: where, as they are now, as they were.
    aimed: Vec<(usize, Vec<u8>, &'static [u8])>,
}

struct Placed {
    values: Vec<Value>,
    /// Instructions as the engine has them and as they are for the raw rays: where, and both.
    swaps: Vec<(usize, &'static [u8], &'static [u8])>,
    /// Everything there is to it could be done.
    all: bool,
    /// Where the engine has how many frames it takes to trust the screen; none: that stays its own.
    trust: Option<usize>,
}

static PLACED: OnceLock<Placed> = OnceLock::new();

pub(super) fn now() -> u8 {
    NOW.load(Relaxed)
}

/// The engine's reflections are the raw ones of this frame, of a ray for each pixel.
pub(super) fn raw() -> bool {
    now() == OFF && PLACED.get().is_some_and(|p| p.all)
}

/// A picture was made with it, or the player asks for it now.
pub(super) fn used() {
    UNUSED.store(0, Relaxed);
}

/// Has the engine write a value into memory of ours.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
unsafe fn keep(base: usize, v: &KeptValue) -> Result<Value, String> {
    let at = base + v.rva;
    let ours = leonida_native_loader::near_data(at, 8).map_err(|e| e.to_string())?;
    // SAFETY: the value lies in the program's own data, and there is room for it at `ours`.
    unsafe { std::ptr::copy_nonoverlapping(at as *const u8, ours as *mut u8, v.bytes) };
    let mut value = Value { value: at, ours, bytes: v.bytes, aimed: Vec::new() };
    for p in v.places {
        let at = base + p.rva;
        let placed = aimed(p.expect, p.address, at, ours).ok_or_else(|| "out of reach".to_owned()).and_then(|new| {
            // SAFETY: by contract; the bytes are compared.
            unsafe { leonida_native_loader::patch(at, p.expect, &new) }.map_err(|e| e.to_string())?;
            value.aimed.push((at, new, p.expect));
            Ok(())
        });
        if let Err(e) = placed {
            // SAFETY: by contract.
            unsafe { value.as_it_was() };
            return Err(format!("+{:#x}: {e}", p.rva));
        }
    }
    Ok(value)
}

/// An instruction at `at` that names its memory by the way from its own end, four bytes from `address` on, for memory at `to`.
pub(super) fn aimed(instruction: &[u8], address: usize, at: usize, to: usize) -> Option<Vec<u8>> {
    let way = i32::try_from(to as i64 - (at + instruction.len()) as i64).ok()?;
    let mut new = instruction.to_vec();
    new.get_mut(address..address + 4)?.copy_from_slice(&way.to_le_bytes());
    Some(new)
}

impl Value {
    /// The engine writes it itself again.
    ///
    /// # Safety
    /// As [`keep`].
    unsafe fn as_it_was(self) {
        for (at, new, old) in self.aimed {
            // SAFETY: by contract; the bytes are compared.
            let _ = unsafe { leonida_native_loader::patch(at, &new, old) };
        }
    }

    /// The engine's frames find nothing there, or what the engine wrote last.
    fn set(&self, off: bool) {
        // SAFETY: both stay for as long as the program does. The engine's threads read the value while it is written: it is one number, on its own size.
        unsafe {
            match self.bytes {
                1 => (*(self.value as *const AtomicU8)).store(if off { 0 } else { (*(self.ours as *const AtomicU8)).load(Relaxed) }, Relaxed),
                _ => (*(self.value as *const AtomicU32)).store(if off { 0 } else { (*(self.ours as *const AtomicU32)).load(Relaxed) }, Relaxed),
            }
        }
    }
}

/// `LEONIDA_NATIVE_RR_SCREEN_RAYS`: on without a word.
fn screen_rays(asked: Option<&str>) -> bool {
    !asked.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// How many frames the engine takes to trust the screen, at `value`: none while its reflections are `raw`, or as many as `were` when that began. It may have
/// written its own anew since, with its settings.
fn trust(value: &AtomicU32, were: &AtomicU32, raw: bool) {
    let at_once = TRUST_AT_ONCE.to_bits();
    if raw {
        let now = value.swap(at_once, Relaxed);
        if now != at_once {
            were.store(now, Relaxed);
        }
    } else {
        let were = were.swap(0, Relaxed);
        if were != 0 {
            _ = value.compare_exchange(at_once, were, Relaxed, Relaxed);
        }
    }
}

/// Gets it all ready and off, before the engine runs.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(in crate::render) unsafe fn off(base: usize) {
    NOW.store(STAY, Relaxed);
    let Some(build) = leonida_native_game::identify(crate::title::BUILD) else { return };
    let screen = screen_rays(std::env::var("LEONIDA_NATIVE_RR_SCREEN_RAYS").ok().as_deref());
    // SAFETY: by contract.
    if let Some(placed) = unsafe { place(base, build, screen) } {
        placed.values.iter().for_each(|v| v.set(true));
        NOW.store(OFF, Relaxed);
        if placed.all {
            let screen = if placed.trust.is_some() { "what the screen shows as it is there" } else { "none of screen space" };
            tracing::info!("Ray Reconstruction: the engine's reflections: no filters, a ray for each pixel as far as its budget goes, {screen}, nothing of earlier frames");
        }
        _ = PLACED.set(placed);
    }
}

/// `screen`: what the screen shows stays.
///
/// # Safety
/// As [`off`].
unsafe fn place(base: usize, build: &KnownBuild, screen: bool) -> Option<Placed> {
    let mut placed = Placed { values: Vec::new(), swaps: Vec::new(), all: true, trust: None };
    for v in build.denoiser_filters {
        // SAFETY: the caller's.
        match unsafe { keep(base, v) } {
            Ok(value) => placed.values.push(value),
            Err(e) => {
                tracing::warn!("Ray Reconstruction: the engine's filters stay ({}): {e}", v.name);
                // SAFETY: the caller's.
                placed.values.into_iter().for_each(|v| unsafe { v.as_it_was() });
                return None;
            }
        }
    }
    let mut one = |p: &'static CodePatch| {
        // SAFETY: the caller's; the bytes are compared.
        let done = unsafe { leonida_native_loader::patch(base + p.rva, p.expect, p.write) };
        if let Err(e) = &done {
            placed.all = false;
            tracing::warn!("Ray Reconstruction: the engine's stays ({} at +{:#x}): {e}", p.name, p.rva);
        }
        done.is_ok()
    };
    let raw = build.raw_reflections.iter().filter(|p| !(screen && p.name == NOT_ON_SCREEN));
    let swaps: Vec<_> = raw.filter(|p| one(p)).map(|p| (base + p.rva, p.expect, p.write)).collect();
    build.full_reflections.iter().for_each(|p| _ = one(p));
    placed.swaps = swaps;
    placed.trust = screen.then_some(base + build.screen_trust);
    Some(placed)
}

/// The engine ended a frame: they go off or come back, if that is due.
pub(in crate::render) fn frame() {
    let Some(placed) = PLACED.get() else { return };
    let was = now();
    let off = on() && super::super::upscaler::is_dlss() && UNUSED.fetch_add(1, Relaxed) < PATIENCE;
    placed.values.iter().for_each(|v| v.set(off));
    if let Some(at) = placed.trust {
        static WERE: AtomicU32 = AtomicU32::new(0);
        // SAFETY: a number of this build's on its own size, which stays for as long as the program does; the engine reads and writes it whole.
        trust(unsafe { &*(at as *const AtomicU32) }, &WERE, off);
    }
    if off == (was == OFF) {
        return;
    }
    for (at, engine, raw) in &placed.swaps {
        let (old, new) = if off { (engine, raw) } else { (raw, engine) };
        // SAFETY: an instruction of the engine's in eight bytes that are written at once; both of it are whole and as long.
        if let Err(e) = unsafe { leonida_native_loader::swap(*at, old, new) } {
            tracing::warn!("Ray Reconstruction: a switch of the engine's at {at:#x} stays: {e}");
        }
    }
    NOW.store(if off { OFF } else { BACK }, Relaxed);
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Relaxed) < 20 {
        tracing::info!("Ray Reconstruction: the engine's own filters of reflections are {}", if off { "off again" } else { "back, as it makes no pictures" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_the_engines_again() {
        let (value, ours) = (AtomicU32::new(4), AtomicU32::new(4));
        let v = Value { value: &raw const value as usize, ours: &raw const ours as usize, bytes: 4, aimed: Vec::new() };
        v.set(true);
        assert_eq!(value.load(Relaxed), 0);
        // (The engine reads its settings meanwhile.)
        ours.store(7, Relaxed);
        v.set(true);
        assert_eq!(value.load(Relaxed), 0);
        v.set(false);
        assert_eq!(value.load(Relaxed), 7);
        // One of a byte leaves its neighbours alone.
        let (value, ours) = (AtomicU32::new(0x0505_0501), AtomicU32::new(1));
        let v = Value { value: &raw const value as usize, ours: &raw const ours as usize, bytes: 1, aimed: Vec::new() };
        v.set(true);
        assert_eq!(value.load(Relaxed), 0x0505_0500);
        v.set(false);
        assert_eq!(value.load(Relaxed), 0x0505_0501);
    }

    /// The screen is trusted at once while the reflections are raw, and as the engine has it behind them, also where it wrote its own meanwhile.
    #[test]
    fn the_screen_is_trusted_at_once_or_as_the_engine_has_it() {
        let (value, were) = (AtomicU32::new(8f32.to_bits()), AtomicU32::new(0));
        let now = || f32::from_bits(value.load(Relaxed));
        trust(&value, &were, false);
        assert_eq!(now(), 8.0, "nothing to give back");
        for _ in 0..3 {
            trust(&value, &were, true);
            assert_eq!(now(), -1.0);
        }
        value.store(4f32.to_bits(), Relaxed);
        trust(&value, &were, true);
        assert_eq!(now(), -1.0);
        trust(&value, &were, false);
        assert_eq!(now(), 4.0);
        trust(&value, &were, true);
        value.store(6f32.to_bits(), Relaxed);
        trust(&value, &were, false);
        assert_eq!(now(), 6.0, "what the engine wrote last");
        assert!(screen_rays(None) && screen_rays(Some("1")) && !screen_rays(Some(" 0 ")) && !screen_rays(Some("off")));
    }

    /// The engine's writes go elsewhere, and the instruction is otherwise the same.
    #[test]
    fn the_engines_writes_are_aimed_anew() {
        let build = leonida_native_game::identify(crate::title::BUILD).unwrap();
        let base = 0x1_4000_0000usize;
        for (v, p) in build.denoiser_filters.iter().flat_map(|v| v.places.iter().map(move |p| (v, p))) {
            let at = base + p.rva;
            assert_eq!(aimed(p.expect, p.address, at, base + v.rva).as_deref(), Some(p.expect), "{}", v.name);
            let to = base - 0x1_0000;
            let new = aimed(p.expect, p.address, at, to).unwrap();
            let way = i32::from_le_bytes(new[p.address..p.address + 4].try_into().unwrap());
            assert_eq!((at + new.len()).wrapping_add_signed(way as isize), to);
            assert_eq!((&new[..p.address], &new[p.address + 4..]), (&p.expect[..p.address], &p.expect[p.address + 4..]));
            assert_eq!(aimed(p.expect, p.address, at, at + (1 << 32)), None);
        }
    }

    /// In memory laid out as the program is: all of it gets ready, and what does not fit leaves the engine's as it was.
    #[test]
    fn it_gets_ready_whole_or_leaves_the_filters_alone() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, VirtualAlloc};
        let build = leonida_native_game::identify(crate::title::BUILD).unwrap();
        // SAFETY: a range of our own, which stays.
        let base = unsafe { VirtualAlloc(None, 0x700_0000, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert_ne!(base, 0);
        let write = |rva: usize, bytes: &[u8]| {
            let at = (base + rva) as *mut u8;
            // SAFETY: within the range; committing it again keeps what is there.
            unsafe {
                assert!(!VirtualAlloc(Some(at as _), bytes.len(), MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
            }
        };
        // SAFETY: of what was written so.
        let read = |rva: usize, len: usize| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) }.to_vec();
        let places = || build.denoiser_filters.iter().flat_map(|v| v.places);
        for v in build.denoiser_filters {
            write(v.rva, &[1, 0, 0, 0][..v.bytes]);
        }
        places().for_each(|p| write(p.rva, p.expect));
        build.raw_reflections.iter().chain(build.full_reflections).for_each(|p| write(p.rva, p.expect));

        // The last place is not as it should be: those before it are the engine's again.
        let last = places().last().unwrap();
        write(last.rva, &vec![0xCC; last.expect.len()]);
        // SAFETY: nothing of it runs.
        assert!(unsafe { place(base, build, false) }.is_none());
        write(last.rva, last.expect);
        assert!(places().all(|p| read(p.rva, p.expect.len()) == p.expect));
        assert!(build.raw_reflections.iter().all(|p| read(p.rva, p.expect.len()) == p.expect));

        // SAFETY: as above.
        let placed = unsafe { place(base, build, false) }.unwrap();
        assert!(placed.trust.is_none() && placed.all && placed.values.len() == build.denoiser_filters.len() && placed.swaps.len() == build.raw_reflections.len());
        assert!(build.raw_reflections.iter().chain(build.full_reflections).all(|p| read(p.rva, p.write.len()) == p.write));
        for (v, at) in placed.values.iter().zip(build.denoiser_filters) {
            v.set(true);
            assert!(read(at.rva, at.bytes).iter().all(|b| *b == 0), "{}", at.name);
            v.set(false);
            assert_eq!(read(at.rva, 1), [1], "{}", at.name);
        }
        for (at, engine, raw) in &placed.swaps {
            // SAFETY: as above.
            unsafe { leonida_native_loader::swap(*at, raw, engine) }.unwrap();
        }
        assert!(build.raw_reflections.iter().all(|p| read(p.rva, p.expect.len()) == p.expect));

        // With what the screen shows: that place is left as it is, and the number beside it is known.
        for v in build.denoiser_filters {
            write(v.rva, &[1, 0, 0, 0][..v.bytes]);
        }
        places().for_each(|p| write(p.rva, p.expect));
        build.full_reflections.iter().for_each(|p| write(p.rva, p.expect));
        // SAFETY: as above.
        let placed = unsafe { place(base, build, true) }.unwrap();
        assert_eq!((placed.trust, placed.all, placed.swaps.len()), (Some(base + build.screen_trust), true, build.raw_reflections.len() - 1));
        for p in build.raw_reflections {
            assert_eq!(read(p.rva, p.write.len()), if p.name == NOT_ON_SCREEN { p.expect } else { p.write }, "{}", p.name);
        }
    }

    #[test]
    fn the_menu_says_whose_filters_run() {
        assert_eq!(behind(&State::Makes, OFF), "");
        assert_eq!(behind(&State::Off, 0), "");
        assert!(behind(&State::Off, BACK).contains("restart with it off"));
        assert!(behind(&State::Not("ray tracing is off".into()), OFF).contains("come back"));
    }
}
