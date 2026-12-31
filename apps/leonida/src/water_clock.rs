//! The clock of the water at the shore and in pools (`LEONIDA_WATER_CLOCK`).
//!
//! The title moves small water on by a thirtieth of a second in each frame, whatever that frame took: the console draws thirty a second. At 60 its waves
//! run twice as fast, at 144 almost five times. The number stands in the function of one water's two passes, which hands it to both: to the first as it
//! is, to the second by its address. They get the time since the last frame's water now: a thirtieth at the most, as after a pause or below 30 frames a
//! second, where the water stays as slow as the console's.
//!
//! On by default. `LEONIDA_WATER_CLOCK=0` (or `off`) leaves the title's thirtieth.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use leonida_game::mips::CallSite;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Where a frame's waters are done, both of them; and where one's first pass and its second are given the time.
const FRAME: CallSite = CallSite { rva: 0x262_66F3, target: 0x2E7_86F0 };
const FIRST: CallSite = CallSite { rva: 0xAA_2A63, target: 0x88_D4F0 };
const SECOND: CallSite = CallSite { rva: 0xAA_2A9A, target: 0xAA_2D40 };

/// The title's step, in seconds: the most there is. And the least: two frames that begin at once.
const THIRTIETH: f32 = 1.0 / 30.0;
const LEAST: f32 = 0.001;

/// The step of the frame at hand (the bits of an `f32`). Its waters are recorded by the thread that set it.
static STEP: AtomicU32 = AtomicU32::new(THIRTIETH.to_bits());
static FRAME_IS: AtomicUsize = AtomicUsize::new(0);
static FIRST_IS: AtomicUsize = AtomicUsize::new(0);
static SECOND_IS: AtomicUsize = AtomicUsize::new(0);

/// How far the water goes on `now`, if it was last done at `before`.
fn step(before: Option<Instant>, now: Instant) -> f32 {
    before.map_or(THIRTIETH, |at| now.saturating_duration_since(at).as_secs_f32()).clamp(LEAST, THIRTIETH)
}

/// In place of the call of [`FRAME`].
extern "system" fn frame(waters: usize, list: usize) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let before = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
    STEP.store(step(before, now).to_bits(), Relaxed);
    // SAFETY: the function this stands in for, with its arguments.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize, usize)>(FRAME_IS.load(Relaxed))(waters, list) }
}

/// In place of the call of [`FIRST`]: its fourth argument is the time.
#[unsafe(naked)]
extern "system" fn first() {
    core::arch::naked_asm!("movss xmm3, dword ptr [rip + {step}]", "jmp qword ptr [rip + {first}]", step = sym STEP, first = sym FIRST_IS)
}

/// In place of the call of [`SECOND`]: its fourth argument is where the time stands, a number of the caller's own.
#[unsafe(naked)]
extern "system" fn second() {
    core::arch::naked_asm!(
        "mov eax, dword ptr [rip + {step}]",
        "mov dword ptr [r9], eax",
        "jmp qword ptr [rip + {second}]",
        step = sym STEP,
        second = sym SECOND_IS,
    )
}

/// Gives the water of the title of build `blake3_hex` at `base` the time a frame took, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_WATER_CLOCK") {
        tracing::info!("small water: a thirtieth of a second in every frame, as the title has it (LEONIDA_WATER_CLOCK)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // (The frame's first: without it the other two hand on the title's own thirtieth.)
    for (site, is, hook) in [
        (FRAME, &FRAME_IS, frame as *const () as usize),
        (FIRST, &FIRST_IS, first as *const () as usize),
        (SECOND, &SECOND_IS, second as *const () as usize),
    ] {
        is.store(base + site.target, Relaxed);
        // SAFETY: the image is this build's (its hash), mapped at `base`, and no title code runs yet. One direct call, compared, of the function the hook
        // goes on to with the same arguments but for the time.
        if let Err(e) = unsafe { leonida_loader::call_site(base + site.rva, &site.bytes(), hook) } {
            tracing::warn!("small water: the title's step at {:#x}: {e}", site.rva);
            return;
        }
    }
    tracing::debug!("small water: goes on by the time a frame took");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ten_seconds_of_water_take_ten_seconds_at_any_frame_rate() {
        for fps in [30u32, 48, 60, 144, 300] {
            let begins = Instant::now();
            let at = |n: u32| begins + Duration::from_secs(10) * n / (10 * fps);
            let all: f32 = (1..=10 * fps).map(|n| step(Some(at(n - 1)), at(n))).sum();
            assert!((all - 10.0).abs() < 0.02, "{fps}: {all}");
        }
        let now = Instant::now();
        assert_eq!([step(None, now), step(Some(now), now + Duration::from_secs(3)), step(Some(now), now)], [THIRTIETH, THIRTIETH, LEAST]);
    }

    /// What the two passes are given, by stand-ins of theirs.
    #[test]
    fn both_passes_get_the_step() {
        extern "system" fn takes(_: usize, _: usize, _: usize, time: f32) -> u32 {
            time.to_bits()
        }
        extern "system" fn reads(_: usize, _: usize, _: usize, time: *const u32) -> u32 {
            // SAFETY: the test's own number.
            unsafe { *time }
        }
        let mine = 0.0125f32.to_bits();
        FIRST_IS.store(takes as *const () as usize, Relaxed);
        SECOND_IS.store(reads as *const () as usize, Relaxed);
        STEP.store(mine, Relaxed);
        let mut theirs = THIRTIETH.to_bits();
        // SAFETY: `first` and `second` go on to the two above with these arguments.
        let got = unsafe {
            let first = std::mem::transmute::<*const (), extern "system" fn(usize, usize, usize, f32) -> u32>(first as *const ());
            let second = std::mem::transmute::<*const (), extern "system" fn(usize, usize, usize, *mut u32) -> u32>(second as *const ());
            [first(1, 2, 3, THIRTIETH), second(1, 2, 3, &mut theirs)]
        };
        assert_eq!((got, theirs), ([mine; 2], mine));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_three_calls_are_there() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for site in [FRAME, FIRST, SECOND] {
            assert_eq!(leonida_core::title_code::in_file(&file, site.rva, 5).expect("in the file"), site.bytes(), "{:#x}", site.rva);
        }
    }
}
