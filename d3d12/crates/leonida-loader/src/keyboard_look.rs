// Ported from GIMZZY larp (GPL-3.0-or-later), crates/larp-hle/src/modules/mouselook.rs, from Darner via CNF-Larp, with Moon's leave.
//! The mouse turning the camera 1:1 (`LEONIDA_KEYBOARD=1`, off by default).
//!
//! Without it the mouse look is the right stick's push (`leonida-hle`'s `gameinput`, `LEONIDA_MOUSE_SENSITIVITY`):
//! the title reads no mouse. With it, the title's look input function is entered through an entry hook
//! ([`crate::callhook`]) and, on its return, the mouse's motion since the last call is added to the camera's
//! heading and pitch in the block the function just filled (Darner's look hook, as GIMZZY larp reduced it).
//! The motion comes from the poll of the stand-in pad, which holds the pointer in the window's middle
//! ([`push_motion`]); `leonida-hle` sends nothing while the pointer is free (F2, a menu, focus lost).
//!
//! Placed only for the 1.0.2.1 hash and the function's first eight bytes, compared before anything is written;
//! another build leaves the title's own and the right stick look in charge ([`active`] stays false).
//! `LEONIDA_MOUSE_SENS` (radians a count of the mouse turns the camera; 0.0015, 0.00005..0.05) and
//! `LEONIDA_MOUSE_INVERT_Y=1`. The look block's offsets and the engine clock's RVA are GIMZZY larp's, for this build.
//!
//! Untested in a run: a tester turns the camera on foot and in a car and watches that the wheel (Tab held)
//! still points the right stick, and that nothing moves while F2 or the F1 menu holds the pointer.

use std::cell::Cell;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::Relaxed};

use crate::callhook::{self, Regs};

/// `LEONIDA_KEYBOARD=1`: the keyboard and mouse the way GIMZZY larp plays them (the mouse turns the camera 1:1,
/// F2 frees the pointer).
pub const KEYBOARD_ENV: &str = "LEONIDA_KEYBOARD";
/// Radians a count of the mouse turns the camera.
pub const SENS_ENV: &str = "LEONIDA_MOUSE_SENS";
/// `1`: moving the mouse up looks down.
pub const INVERT_ENV: &str = "LEONIDA_MOUSE_INVERT_Y";

/// The title's look input function and its first bytes (1.0.2.1): six pushes.
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];
/// The engine's millisecond clock.
const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const DEFAULT_SENS: f32 = 0.0015;
/// Look calls that may be running at once on one thread.
const DEPTH: usize = 8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
static PLACED: AtomicBool = AtomicBool::new(false);
static DX: AtomicI32 = AtomicI32::new(0);
static DY: AtomicI32 = AtomicI32::new(0);
static CAPTURED: AtomicBool = AtomicBool::new(false);

/// What `LEONIDA_KEYBOARD` says.
#[must_use]
pub fn asked() -> bool {
    parse_asked(std::env::var_os(KEYBOARD_ENV).as_deref().and_then(|v| v.to_str()))
}

fn parse_asked(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Whether the look hook is in the title: only then the mouse's motion goes to the camera, and the right stick is
/// left alone.
#[must_use]
pub fn active() -> bool {
    PLACED.load(Relaxed)
}

/// The sensitivity from the text of `LEONIDA_MOUSE_SENS`.
#[must_use]
pub fn parse_sens(value: Option<&str>) -> f32 {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_SENS)
        .clamp(0.00005, 0.05)
}

static SENS: LazyLock<f32> = LazyLock::new(|| parse_sens(std::env::var(SENS_ENV).ok().as_deref()));
static INVERT_Y: LazyLock<bool> = LazyLock::new(|| std::env::var_os(INVERT_ENV).is_some_and(|v| v == "1"));

/// The pointer is the window's now (or has been given back): the motion of before is dropped either way.
pub fn set_captured(on: bool) {
    if CAPTURED.swap(on, Relaxed) != on {
        DX.store(0, Relaxed);
        DY.store(0, Relaxed);
    }
}

/// Mouse counts since the last one, right and down positive. Kept only while the pointer is captured and the hook
/// is in place.
pub fn push_motion(dx: i64, dy: i64) {
    if !active() || !CAPTURED.load(Relaxed) {
        return;
    }
    let clip = |v: i64| i32::try_from(v).unwrap_or(if v < 0 { i32::MIN / 2 } else { i32::MAX / 2 });
    DX.fetch_add(clip(dx), Relaxed);
    DY.fetch_add(clip(dy), Relaxed);
}

/// What the camera turns by for `dx`, `dy` counts: heading and pitch to add. `zoom` is the block's scale of each
/// (a narrow field of view turns slower); one that is not a sane scale counts as 1.
#[must_use]
pub fn turn(dx: i32, dy: i32, sens: f32, invert_y: bool, zoom: (f32, f32)) -> (f32, f32) {
    let scale = |z: f32| if z.is_finite() && (0.02..=2.0).contains(&z) { z } else { 1.0 };
    let heading = -(dx as f32) * sens * scale(zoom.0);
    let up = if invert_y { dy as f32 } else { -(dy as f32) };
    (heading, up * sens * scale(zoom.1))
}

// Plain data: no destructor, so no thread-exit callback is registered with the shared C runtime (AGENTS.md).
thread_local! {
    /// The look calls running on this thread: the real return address and the block, `DEPTH` of them.
    static CALLS: Cell<[(u64, u64); DEPTH]> = const { Cell::new([(0, 0); DEPTH]) };
    static CALLS_N: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved registers and return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    let n = CALLS_N.get();
    if block < 0x1_0000 || block >> 47 != 0 || block & 3 != 0 || n >= DEPTH {
        return;
    }
    let mut calls = CALLS.get();
    calls[n] = (regs.ret, block);
    CALLS.set(calls);
    CALLS_N.set(n + 1);
    regs.ret = AFTER.load(Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let n = CALLS_N.get();
    if n == 0 {
        std::process::abort();
    }
    CALLS_N.set(n - 1);
    let (ret, block) = CALLS.get()[n - 1];
    // SAFETY: `after_stub`'s return address slot.
    unsafe { *slot = ret };
    if !CAPTURED.load(Relaxed) {
        return;
    }
    let (dx, dy) = (DX.swap(0, Relaxed), DY.swap(0, Relaxed));
    if dx == 0 && dy == 0 {
        return;
    }
    let base = BASE.load(Relaxed);
    // SAFETY: `block` is the look block the function just filled; the offsets are those of this build (module
    // header), and the clock lies in the image's data.
    unsafe {
        let at = block as *mut u8;
        let zoom = |offset: usize| at.add(offset).cast::<f32>().read_unaligned();
        let (heading, pitch) = turn(dx, dy, *SENS, *INVERT_Y, (zoom(0x30), zoom(0x34)));
        for (offset, add) in [(0usize, heading), (4, pitch)] {
            let value = at.add(offset).cast::<f32>();
            let now = value.read_unaligned();
            value.write_unaligned(if now.is_finite() { now + add } else { add });
        }
        let now_ms = ((base + ENGINE_TIME_MS) as *const u32).read_unaligned();
        at.add(0x8c).cast::<f32>().write_unaligned(1.0);
        at.add(0x90).cast::<u32>().write_unaligned(now_ms);
        at.add(0x94).write(1);
    }
}

/// Places the look hook for the image mapped at `base` whose original BLAKE3 is `hash`, when [`KEYBOARD_ENV`]
/// asks and the build is 1.0.2.1. Returns whether it is in place.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{KEYBOARD_ENV}: not the 1.0.2.1 executable; the mouse turns the camera through the right stick");
        return false;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(error) => {
            tracing::warn!(%error, "mouse look (1:1) not placed");
            return false;
        }
    };
    AFTER.store(stub, Relaxed);
    BASE.store(base, Relaxed);
    // SAFETY: the caller's promise; `hook_entry` compares the first bytes before it writes.
    if let Err(error) = unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        tracing::warn!(%error, "mouse look (1:1) not placed: the title's code differs");
        return false;
    }
    PLACED.store(true, Relaxed);
    tracing::info!(rva = format_args!("{LOOK_PULL:#x}"), "mouse look (1:1) hook applied (F2 frees the pointer)");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_it_is_one() {
        assert!(!parse_asked(None));
        assert!(!parse_asked(Some("0")));
        assert!(!parse_asked(Some("")));
        assert!(!parse_asked(Some("true")));
        assert!(parse_asked(Some("1")));
    }

    #[test]
    fn the_sensitivity_is_read_and_kept_in_range() {
        assert_eq!(parse_sens(None), DEFAULT_SENS);
        assert_eq!(parse_sens(Some("garbage")), DEFAULT_SENS);
        assert_eq!(parse_sens(Some("NaN")), DEFAULT_SENS);
        assert_eq!(parse_sens(Some(" 0.003 ")), 0.003);
        assert_eq!(parse_sens(Some("5")), 0.05);
        assert_eq!(parse_sens(Some("0")), 0.00005);
    }

    #[test]
    fn motion_turns_the_camera_and_inversion_flips_only_the_pitch() {
        // Right: heading goes negative; down: pitch goes negative.
        let (h, p) = turn(100, 50, 0.002, false, (1.0, 1.0));
        assert!((h + 0.2).abs() < 1e-6 && (p + 0.1).abs() < 1e-6);
        let (h, p) = turn(100, 50, 0.002, true, (1.0, 1.0));
        assert!((h + 0.2).abs() < 1e-6 && (p - 0.1).abs() < 1e-6);
        // The zoom scales, and a scale that makes no sense is 1.
        assert!((turn(100, 0, 0.002, false, (0.5, 1.0)).0 + 0.1).abs() < 1e-6);
        assert!((turn(100, 0, 0.002, false, (f32::NAN, 1.0)).0 + 0.2).abs() < 1e-6);
        assert!((turn(100, 0, 0.002, false, (0.0, 1.0)).0 + 0.2).abs() < 1e-6);
    }

    #[test]
    fn motion_is_dropped_while_the_hook_is_not_in_place() {
        // Nothing places the hook in a test: pushing changes nothing.
        set_captured(true);
        push_motion(10, 10);
        assert_eq!((DX.load(Relaxed), DY.load(Relaxed)), (0, 0));
        set_captured(false);
    }
}
