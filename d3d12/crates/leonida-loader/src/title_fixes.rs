//! Two faults of the title's own code, fixed in the 1.0.2.1 image before it runs.
//!
//! **The audio mix's lock** (`LEONIDA_AUDIO_MIX_UNLOCK`, on unless `0`). The title's audio mix takes the stream
//! manager's lock and, when the manager has no output stream, returns at once without giving it back. The
//! manager has no stream when the title's setup of the default playback device failed (seen on a PC whose
//! playback device never had its spatial sound set): the title then runs its engine without an output. The job
//! worker that ran the mix keeps the lock, the audio thread waits for it for ever, nothing empties the effect
//! command buffers the game thread fills each tick, and the title breaks in a command buffer write once one is
//! full, about 15 s in. The early return's `je` is pointed at the function's own exit that gives the lock back
//! (same frame, same epilogue but for the unlock): the title then runs without sound. An entry hook of the
//! title's switch to its mode without an output says when that happens. The path is never taken while the
//! title has an output, so normal runs are unchanged.
//!
//! **The rain height range** (`LEONIDA_RAIN_RANGE=1`, off by default). In rain the title draws a top-down depth
//! map around the camera and a later pass turns it into world heights with the volume's top and bottom (the
//! ground fog and the weathering read the result). The game tick writes the view and the range together; the
//! phase's prepare, at the update/render sync, copies the view for the depth draws but not the range, which the
//! pass reads when the render thread records it, after the next tick may have written the next frame's. The
//! fog is then wrong for a frame whenever the range changes. The range is copied right after the prepare
//! (a detour) and the pass's two reads of it (two calls of the phase's getter, each followed by one load) are
//! pointed at the copy. The control line: how many of the pass's reads found the phase's own range moved on
//! (logged at powers of two).
//!
//! Only offsets and short byte signatures of the build are here (asset policy). Every place is compared with its
//! bytes before anything is written, and nothing is placed for another build.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// `LEONIDA_AUDIO_MIX_UNLOCK`: the audio mix's early return gives its lock back; on unless `0`.
pub const AUDIO_MIX_UNLOCK_ENV: &str = "LEONIDA_AUDIO_MIX_UNLOCK";
/// `LEONIDA_RAIN_RANGE=1`: the rain height range is read with the view it belongs to; off by default.
pub const RAIN_RANGE_ENV: &str = "LEONIDA_RAIN_RANGE";

/// The early return's `je rel32`, after the lock and the test of the manager's stream count.
const MIX_EARLY_RETURN: usize = 0x526_7747;
const MIX_EARLY_RETURN_BYTES: [u8; 6] = [0x0F, 0x84, 0xAE, 0x05, 0x00, 0x00];
/// The function's exit that gives the lock back, and its first 16 bytes: `mov rcx, rdi`, the frame's
/// `add rsp, 468h` and the first six of its eight register pops (the rest of the exit is two pops,
/// `vzeroupper` and the jump to the unlock).
const MIX_UNLOCK_EXIT: usize = 0x526_7C7F;
const MIX_UNLOCK_EXIT_BYTES: [u8; 16] = [
    0x48, 0x89, 0xF9, 0x48, 0x81, 0xC4, 0x68, 0x04, 0x00, 0x00, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C,
];
/// The title's switch to and from its mode without an output (`on` in `dl`): `push rsi, rdi, rbx; sub rsp, 20h`.
const NO_OUTPUT: usize = 0x5A6_5430;
const NO_OUTPUT_ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20];

/// The rain phase's prepare (`push rsi, rdi; sub rsp, 38h`), run for every phase at the update/render sync.
const RAIN_PREPARE: usize = 0x200_E050;
const RAIN_PREPARE_ENTRY: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38];
/// The height pass's two calls of the phase's getter: the load after the first reads the top, after the
/// second the bottom.
const RAIN_READS: [(usize, [u8; 5]); 2] = [
    (0x359_DEFD, [0xE8, 0x2E, 0xB5, 0xC0, 0xFD]),
    (0x359_DF10, [0xE8, 0x1B, 0xB5, 0xC0, 0xFD]),
];
/// Where the phase object holds the top, then the bottom (two floats).
const RAIN_RANGE_AT: usize = 0xF50;

/// Whether the audio fix applies, given [`AUDIO_MIX_UNLOCK_ENV`]'s value: always but for `0`.
pub fn audio_fix_asked(switch: Option<&str>) -> bool {
    switch.is_none_or(|value| value.trim() != "0")
}

/// Whether the rain fix applies, given [`RAIN_RANGE_ENV`]'s value: only when set to something other than `0`.
pub fn rain_fix_asked(switch: Option<&str>) -> bool {
    switch.is_some_and(|value| !value.trim().is_empty() && value.trim() != "0")
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The `je rel32` at `at` that goes to `to`, or `None` out of reach.
fn je_to(at: usize, to: usize) -> Option<[u8; 6]> {
    let rel = i32::try_from(to as i64 - (at as i64 + 6)).ok()?;
    let mut code = [0x0F, 0x84, 0, 0, 0, 0];
    code[2..].copy_from_slice(&rel.to_le_bytes());
    Some(code)
}

/// Whether the title is in its mode without an output, as the last switch to it said.
static NO_OUTPUT_MODE: AtomicBool = AtomicBool::new(false);

/// At the entry of the title's switch to or from its mode without an output.
unsafe extern "C" fn output_mode(regs: *mut crate::callhook::Regs) {
    // SAFETY: the thunk passes its saved registers.
    let on = unsafe { (*regs).rdx } & 0xFF != 0;
    let was = NO_OUTPUT_MODE.swap(on, Ordering::Relaxed);
    if on && !was {
        tracing::warn!(
            "audio: the title found no audio output it could use and runs without sound (until the playback \
             device changes or the game restarts)"
        );
    } else if !on && was {
        tracing::info!("audio: the title has an audio output again");
    }
}

/// Places both fixes the switches ask for in the image mapped at `base` whose original BLAKE3 is `hash`.
/// Returns how many were placed.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> usize {
    if !crate::hooks::is_build_1_0_2_1(hash) {
        return 0;
    }
    let mut placed = 0;
    // SAFETY: as ours.
    if audio_fix_asked(env(AUDIO_MIX_UNLOCK_ENV).as_deref()) && unsafe { place_audio(base) } {
        placed += 1;
    }
    // SAFETY: as ours.
    if rain_fix_asked(env(RAIN_RANGE_ENV).as_deref()) && unsafe { place_rain(base) } {
        placed += 1;
    }
    placed
}

/// The audio fix at `base`; whether the mix's jump was changed.
///
/// # Safety
/// As [`place`].
unsafe fn place_audio(base: usize) -> bool {
    // SAFETY: the build's image, no title code runs yet; `hook_entry` compares the prologue first.
    if let Err(e) =
        unsafe { crate::callhook::hook_entry(base + NO_OUTPUT, &NO_OUTPUT_ENTRY, output_mode) }
    {
        tracing::warn!(
            "{AUDIO_MIX_UNLOCK_ENV}: the switch to the mode without an audio output not watched: {e}"
        );
    }
    // SAFETY: as ours.
    unsafe { point_early_return(base + MIX_EARLY_RETURN, base + MIX_UNLOCK_EXIT) }
}

/// Points the `je` at `early` (whose bytes must be [`MIX_EARLY_RETURN_BYTES`]) at `exit` (whose first bytes must
/// be [`MIX_UNLOCK_EXIT_BYTES`]); whether it was changed. Nothing is written unless both match.
///
/// # Safety
/// `early` and `exit` are mapped code of one function, with at least their checked bytes readable; no thread runs
/// the `je`.
unsafe fn point_early_return(early: usize, exit: usize) -> bool {
    // SAFETY: by the contract.
    let found =
        unsafe { std::slice::from_raw_parts(exit as *const u8, MIX_UNLOCK_EXIT_BYTES.len()) };
    if found != MIX_UNLOCK_EXIT_BYTES {
        tracing::warn!("{AUDIO_MIX_UNLOCK_ENV}: not placed, the unlocking exit is {found:02x?}");
        return false;
    }
    let Some(new) = je_to(early, exit) else {
        return false;
    };
    // SAFETY: the bytes are compared before the write; a `je rel32` becomes one of the same length to another
    // exit of the same function; no title code runs yet.
    match unsafe { crate::detour::patch(early, &MIX_EARLY_RETURN_BYTES, &new) } {
        Ok(()) => {
            tracing::debug!(
                "audio mix: the early return without an output stream gives the stream lock back"
            );
            true
        }
        Err(e) => {
            tracing::warn!("{AUDIO_MIX_UNLOCK_ENV}: the audio mix's early return not changed: {e}");
            false
        }
    }
}

/// The rain prepare as it was.
static RAIN_PREPARE_AS_WAS: AtomicUsize = AtomicUsize::new(0);
/// The top and the bottom as the phase had them at its last prepare (the floats' bits), laid out as the
/// phase has them, so the title's two loads read them here.
static RANGE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// The phase object, from its last prepare (for the control count).
static PHASE: AtomicUsize = AtomicUsize::new(0);
/// The pass's reads of the copy, and those at which the phase's own range had moved on.
static READS: AtomicU64 = AtomicU64::new(0);
static MOVED: AtomicU64 = AtomicU64::new(0);

/// In place of the rain phase's prepare: the prepare, then the range that goes with the view it copied.
extern "system" fn rain_prepared(phase: usize) -> u64 {
    // SAFETY: the function as it was, stored before the detour was written.
    let original: extern "system" fn(usize) -> u64 =
        unsafe { std::mem::transmute(RAIN_PREPARE_AS_WAS.load(Ordering::Acquire)) };
    let result = original(phase);
    if phase != 0 {
        // SAFETY: two floats of the phase object whose prepare just ran; read as bits.
        let pair = unsafe { ((phase + RAIN_RANGE_AT) as *const [u32; 2]).read_unaligned() };
        RANGE[0].store(pair[0], Ordering::Relaxed);
        RANGE[1].store(pair[1], Ordering::Relaxed);
        PHASE.store(phase, Ordering::Relaxed);
    }
    result
}

/// The address the getter's caller adds [`RAIN_RANGE_AT`] to, so that its load reads the copy.
fn copy_address() -> usize {
    (RANGE.as_ptr() as usize).wrapping_sub(RAIN_RANGE_AT)
}

/// In place of the phase's getter at the height pass's two calls.
extern "system" fn rain_range_read() -> usize {
    let reads = READS.fetch_add(1, Ordering::Relaxed) + 1;
    let phase = PHASE.load(Ordering::Relaxed);
    if phase != 0 {
        // SAFETY: two floats of the phase object, which lives as long as the title's render phases; the tick
        // may be writing them, and either value is a range it had.
        let live = unsafe { ((phase + RAIN_RANGE_AT) as *const [u32; 2]).read_volatile() };
        let copy = [
            RANGE[0].load(Ordering::Relaxed),
            RANGE[1].load(Ordering::Relaxed),
        ];
        if live != copy {
            let moved = MOVED.fetch_add(1, Ordering::Relaxed) + 1;
            if moved.is_power_of_two() {
                tracing::debug!(
                    "rain height range: {moved} of {reads} reads by the height pass found the phase's own range \
                     moved on; they read the copy taken with the view"
                );
            }
        }
    }
    copy_address()
}

/// The rain fix at `base`; whether it was placed whole.
///
/// # Safety
/// As [`place`].
unsafe fn place_rain(base: usize) -> bool {
    for (rva, bytes) in RAIN_READS {
        // SAFETY: a read of the build's code.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, 5) } != bytes {
            tracing::warn!(
                "{RAIN_RANGE_ENV}: not placed, the height pass's call at title+{rva:#x} is other code"
            );
            return false;
        }
    }
    // SAFETY: the entry's bytes are compared before the write; no title code runs yet.
    if let Err(e) = unsafe {
        crate::detour::detour(
            base + RAIN_PREPARE,
            &RAIN_PREPARE_ENTRY,
            &[],
            rain_prepared as *const () as usize,
            &RAIN_PREPARE_AS_WAS,
        )
    } {
        tracing::warn!("{RAIN_RANGE_ENV}: the rain phase's prepare not placed: {e}");
        return false;
    }
    let [(first, first_bytes), (second, second_bytes)] = RAIN_READS;
    let hook = rain_range_read as *const () as usize;
    // SAFETY: direct calls of the build, compared above; the hook has the getter's signature.
    if let Err(e) = unsafe { crate::detour::call_site(base + first, &first_bytes, hook) } {
        tracing::warn!(
            "{RAIN_RANGE_ENV}: the height pass's first read not changed: {e}; it reads as it did"
        );
        return true;
    }
    // SAFETY: as above.
    if let Err(e) = unsafe { crate::detour::call_site(base + second, &second_bytes, hook) } {
        // The two reads must be of the same range: the first goes back to the title's getter.
        // SAFETY: the five bytes just written there, given back.
        let now: [u8; 5] = unsafe { ((base + first) as *const [u8; 5]).read() };
        // SAFETY: as above.
        let back = unsafe { crate::detour::patch(base + first, &now, &first_bytes) };
        tracing::warn!(
            "{RAIN_RANGE_ENV}: the height pass's second read not changed: {e}; the first put back: {back:?}"
        );
        return true;
    }
    tracing::debug!("rain height range: copied with the view, the height pass reads the copy");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_audio_fix_is_on_unless_zero() {
        assert!(audio_fix_asked(None));
        assert!(audio_fix_asked(Some("1")));
        assert!(!audio_fix_asked(Some("0")));
        assert!(!audio_fix_asked(Some(" 0 ")));
    }

    #[test]
    fn the_rain_fix_is_off_unless_asked() {
        assert!(!rain_fix_asked(None));
        assert!(!rain_fix_asked(Some("")));
        assert!(!rain_fix_asked(Some("0")));
        assert!(rain_fix_asked(Some("1")));
    }

    /// The early return goes from the plain epilogue (after the unlocking exit) to the unlocking exit, and stays a
    /// `je rel32` of the same length.
    #[test]
    fn the_early_return_is_pointed_at_the_unlocking_exit() {
        let next = MIX_EARLY_RETURN as i64 + 6;
        assert_eq!(MIX_EARLY_RETURN_BYTES[..2], [0x0F, 0x84]);
        let old = i32::from_le_bytes(MIX_EARLY_RETURN_BYTES[2..].try_into().unwrap()) as i64;
        assert!(
            next + old > MIX_UNLOCK_EXIT as i64,
            "the plain epilogue follows the unlocking exit"
        );
        let new = je_to(MIX_EARLY_RETURN, MIX_UNLOCK_EXIT).expect("in reach");
        assert_eq!(new, [0x0F, 0x84, 0x32, 0x05, 0x00, 0x00]);
        assert_eq!(je_to(0, 1 << 40), None);
    }

    #[test]
    fn the_checked_bytes_are_short() {
        assert!(MIX_UNLOCK_EXIT_BYTES.len() <= 16);
        assert!(NO_OUTPUT_ENTRY.len() >= 5 && NO_OUTPUT_ENTRY.len() <= 16);
        assert!(RAIN_PREPARE_ENTRY.len() >= 5 && RAIN_PREPARE_ENTRY.len() <= 16);
    }

    /// Both reads call the same getter, so both read the same phase.
    #[test]
    fn the_two_reads_call_one_getter() {
        let callee = |(rva, bytes): (usize, [u8; 5])| {
            assert_eq!(bytes[0], 0xE8);
            rva as i64 + 5 + i64::from(i32::from_le_bytes(bytes[1..].try_into().unwrap()))
        };
        assert_eq!(callee(RAIN_READS[0]), callee(RAIN_READS[1]));
    }

    #[test]
    fn the_loads_after_the_getter_read_the_copy() {
        RANGE[0].store(1.5f32.to_bits(), Ordering::Relaxed);
        RANGE[1].store((-2.0f32).to_bits(), Ordering::Relaxed);
        let at = copy_address().wrapping_add(RAIN_RANGE_AT);
        // SAFETY: the copy's two atomics, as the title's loads read them.
        let pair = unsafe { (at as *const [u32; 2]).read() };
        assert_eq!(pair, [1.5f32.to_bits(), (-2.0f32).to_bits()]);
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let other = blake3::hash(b"another build");
        // SAFETY: nothing is read or written: the hash is refused first.
        assert_eq!(unsafe { place(0x1000, &other) }, 0);
    }

    /// A buffer with the `je` at 0 and the exit at 0x40.
    fn mix_code() -> Vec<u8> {
        let mut code = vec![0xCCu8; 0x60];
        code[..6].copy_from_slice(&MIX_EARLY_RETURN_BYTES);
        code[0x40..0x50].copy_from_slice(&MIX_UNLOCK_EXIT_BYTES);
        code
    }

    #[test]
    fn the_jump_is_not_changed_when_the_exit_is_other_code() {
        let mut code = mix_code();
        code[0x4F] ^= 0xFF;
        let at = code.as_ptr() as usize;
        // SAFETY: our buffer; the exit's bytes differ, so nothing is written.
        assert!(!unsafe { point_early_return(at, at + 0x40) });
        assert_eq!(code[..6], MIX_EARLY_RETURN_BYTES);
    }

    #[test]
    fn the_jump_is_not_changed_when_it_is_other_code() {
        let mut code = mix_code();
        code[5] ^= 0xFF;
        let before = code.clone();
        let at = code.as_ptr() as usize;
        // SAFETY: our buffer; the jump's bytes differ, so `patch` refuses before it writes.
        assert!(!unsafe { point_early_return(at, at + 0x40) });
        assert_eq!(code, before);
    }

    #[test]
    fn the_jump_goes_to_the_exit_when_both_match() {
        let code = mix_code();
        let at = code.as_ptr() as usize;
        // SAFETY: our buffer, readable and executable or not: `patch` changes its protection for the write.
        assert!(unsafe { point_early_return(at, at + 0x40) });
        // SAFETY: our buffer, just written.
        let now = unsafe { std::slice::from_raw_parts(at as *const u8, 6) };
        assert_eq!(now, [0x0F, 0x84, 0x3A, 0, 0, 0]);
    }
}
