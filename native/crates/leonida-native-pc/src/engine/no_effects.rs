//! Without effects on the picture their target is not cleared again, and nothing looks through it.
//!
//! One pass of the engine's clears a target and draws the effects of the frame into it; nothing else writes there. Behind the pass the engine sorts the
//! picture's tiles by what the target holds and shades those with an effect. Most frames have none: a whole target is cleared from nought to nought and
//! read for nothing.
//!
//! The pass begins by setting the engine's two counts of effects drawn to nought, so just before that they say what the last pass drew. A pass that
//! found no effect in the set and counted no draw left the target as the clear made it. Then the next clear is left out, by the "no clear" the engine
//! itself says where the pass runs twice in a frame; and behind a pass that leaves nought, the work that reads the target is left out. Where the engine
//! makes the target anew, nothing is known of it. (A target of ours has memory of its own, which no other is laid over.)
//!
//! `LEONIDA_NATIVE_NO_EFFECTS=0`: the engine's own way. (origin: NOTICE.md)
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

const SWITCH: &str = "LEONIDA_NATIVE_NO_EFFECTS";

/// A call of the engine's: where, its bytes, and what it calls.
struct Call {
    at: usize,
    old: [u8; 5],
    to: usize,
}

const BEGIN: Call = Call { at: 0x0335_5677, old: [0xE8, 0x24, 0x01, 0xCC, 0xFE], to: 0x0201_57A0 };
const CLEAR: Call = Call { at: 0x00CF_0350, old: [0xE8, 0x9B, 0x00, 0x00, 0x00], to: 0x00CF_03F0 };
const MADE: Call = Call { at: 0x0577_A4DC, old: [0xE8, 0xDF, 0xA8, 0x03, 0xFB], to: 0x007B_4DC0 };
const READ: Call = Call { at: 0x0329_6527, old: [0xE8, 0x24, 0x88, 0x27, 0xFE], to: 0x0150_ED50 };

/// The code that counts the effects of the set and those drawn (`inc [..]`, `mov r14d, [..]` twice), and the counts it names.
const COUNTS: [(usize, &[u8], usize); 3] = [
    (0x0044_5AA0, &[0xFF, 0x05, 0x26, 0x31, 0xD4, 0x08], 0x0918_8BCC),
    (0x04F8_0411, &[0x44, 0x8B, 0x35, 0xC4, 0x87, 0x20, 0x04], 0x0918_8BDC),
    (0x04F8_0520, &[0x44, 0x8B, 0x35, 0xB9, 0x86, 0x20, 0x04], 0x0918_8BE0),
];

/// Where a target of the engine's has its texture.
const TEXTURE: usize = 8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static TARGET: Target = Target { nought: AtomicUsize::new(0), effects: AtomicU32::new(0) };
/// Clears asked for and left out, and the reads left out.
static SEEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What is known of the target. Written by the thread that records the pass, and where the engine makes the target, when no pass is recorded.
struct Target {
    /// The texture that was cleared last (nought: something may be in it).
    nought: AtomicUsize,
    /// The effects in the set when the last pass began.
    effects: AtomicU32,
}

impl Target {
    /// A pass begins with `effects` in the set; `drew`: the engine counted a draw since the one before began.
    fn begins(&self, drew: bool, effects: u32) {
        if self.effects.swap(effects, Relaxed) != 0 || drew {
            self.nought.store(0, Relaxed);
        }
    }

    /// Whether `texture` is nought already where the engine clears it. Behind the call it is, either way.
    fn cleared(&self, texture: usize) -> bool {
        self.nought.swap(texture, Relaxed) == texture && texture != 0
    }

    /// Whether the pass that is over left nought.
    fn still(&self, drew: bool) -> bool {
        !drew && self.effects.load(Relaxed) == 0 && self.nought.load(Relaxed) != 0
    }

    fn made_anew(&self) {
        self.nought.store(0, Relaxed);
    }
}

type Four = extern "system" fn(usize, usize, usize, usize) -> usize;
type Clears = extern "system" fn(usize, u32, *const usize, usize, u8, u8, u8) -> usize;

fn engines(call: &Call) -> usize {
    BASE.load(Acquire) + call.to
}

fn count(which: usize) -> u32 {
    // SAFETY: an aligned count in the engine's data, whose code was compared (`install`).
    unsafe { ((BASE.load(Acquire) + COUNTS[which].2) as *const u32).read_volatile() }
}

fn drew() -> bool {
    count(1) != 0 || count(2) != 0
}

extern "system" fn begins(a: usize, b: usize, c: usize, d: usize) -> usize {
    TARGET.begins(drew(), count(0));
    // SAFETY: what the engine calls here, with what it gives it.
    let engines_own = unsafe { std::mem::transmute::<usize, Four>(engines(&BEGIN)) };
    engines_own(a, b, c, d)
}

extern "system" fn clears(list: usize, targets: u32, of: *const usize, depth: usize, colour: u8, clear_depth: u8, reads: u8) -> usize {
    // SAFETY: the engine's array of one target; nought where it has none.
    let texture = match unsafe { of.read() } {
        0 => 0,
        // SAFETY: a target of the engine's that lives.
        target => unsafe { ((target + TEXTURE) as *const usize).read() },
    };
    let needless = TARGET.cleared(texture);
    let asked = SEEN[0].fetch_add(1, Relaxed) + 1;
    let left_out = SEEN[1].fetch_add(u64::from(needless), Relaxed) + u64::from(needless);
    if asked == 1000 || asked.is_multiple_of(20_000) {
        tracing::info!("no effects: of {asked} clears of their target {left_out} were needless, and {} looks through it ({SWITCH})", SEEN[2].load(Relaxed));
    }
    // SAFETY: as in `begins`; without a clear it is what the engine's other call of it says.
    let engines_own = unsafe { std::mem::transmute::<usize, Clears>(engines(&CLEAR)) };
    engines_own(list, targets, of, depth, if needless { 0 } else { colour }, clear_depth, reads)
}

extern "system" fn made(a: usize, b: usize, c: usize, d: usize) -> usize {
    TARGET.made_anew();
    // SAFETY: as in `begins`.
    let engines_own = unsafe { std::mem::transmute::<usize, Four>(engines(&MADE)) };
    engines_own(a, b, c, d)
}

/// The engine takes no answer of it.
extern "system" fn read(a: usize, b: usize, c: usize, d: usize) -> usize {
    if TARGET.still(drew()) {
        SEEN[2].fetch_add(1, Relaxed);
        return 0;
    }
    // SAFETY: as in `begins`.
    let engines_own = unsafe { std::mem::transmute::<usize, Four>(engines(&READ)) };
    engines_own(a, b, c, d)
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if std::env::var(SWITCH).is_ok_and(|v| v.trim() == "0") {
        tracing::info!("no effects: their target is cleared and looked through in every frame, the engine's own way ({SWITCH}=0)");
        return Ok(());
    }
    // (The clear's last: until that one is there, nothing is ever known to be nought.)
    let calls = [(&MADE, made as *const () as usize), (&BEGIN, begins as *const () as usize), (&READ, read as *const () as usize), (&CLEAR, clears as *const () as usize)];
    let places = calls.iter().map(|(call, _)| (call.at, &call.old[..])).chain(COUNTS.map(|(at, code, _)| (at, code)));
    for (at, code) in places {
        // SAFETY: by contract; places in the program's code.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.len()) } != code {
            tracing::warn!("no effects: something, a mod perhaps, has changed the place at +{at:#x} before us; that stays, ours is left out");
            return Ok(());
        }
    }
    BASE.store(base, Release);
    for (call, ours) in calls {
        // SAFETY: by contract; a call whose bytes were just compared, and a function of ours of the same kind.
        unsafe { leonida_native_loader::call_site(base + call.at, &call.old, ours) }.map_err(|e| format!("the engine: the effects' target at +{:#x}: {e}", call.at))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: usize = 0x1000;
    const B: usize = 0x2000;

    fn new() -> Target {
        Target { nought: AtomicUsize::new(0), effects: AtomicU32::new(0) }
    }

    /// A pass: what the one before drew, the set now, and whether its clear is needless.
    fn pass(target: &Target, drew: bool, effects: u32, texture: usize) -> bool {
        target.begins(drew, effects);
        target.cleared(texture)
    }

    #[test]
    fn a_clear_is_needless_behind_a_pass_that_drew_nothing() {
        let t = new();
        assert!(!pass(&t, false, 0, A), "never cleared yet");
        assert!(pass(&t, false, 0, A));
        // This one draws, into a target that is nought yet.
        assert!(pass(&t, false, 3, A));
        assert!(!pass(&t, true, 0, A));
        assert!(pass(&t, false, 0, A));
    }

    #[test]
    fn effects_in_the_set_or_a_draw_keep_the_clear() {
        let t = new();
        pass(&t, false, 2, A);
        assert!(!pass(&t, false, 0, A), "in the set, no draw counted");
        assert!(!pass(&t, true, 0, A), "a draw, none in the set");
        // A second pass of a frame, which has no clear: only its beginning is seen.
        t.begins(false, 1);
        assert!(!pass(&t, true, 0, A));
    }

    #[test]
    fn another_a_new_and_no_target_are_cleared() {
        let t = new();
        pass(&t, false, 0, A);
        assert!(!pass(&t, false, 0, B));
        assert!(!pass(&t, false, 0, A));
        t.made_anew();
        assert!(!pass(&t, false, 0, A));
        assert!(!pass(&t, false, 0, 0));
        assert!(!pass(&t, false, 0, 0));
    }

    #[test]
    fn it_is_looked_through_unless_the_pass_left_nought() {
        let t = new();
        t.begins(false, 0);
        assert!(!t.still(false), "never cleared");
        t.cleared(A);
        assert!(t.still(false));
        assert!(!t.still(true));
        pass(&t, false, 2, A);
        assert!(!t.still(false), "effects in the set");
        pass(&t, true, 0, A);
        assert!(t.still(false));
        t.made_anew();
        assert!(!t.still(false));
    }

    #[test]
    fn the_calls_and_the_counts_name_what_is_written_here() {
        let named = |at: usize, code: &[u8]| (at + code.len()).wrapping_add_signed(i32::from_le_bytes(*code.last_chunk().unwrap()) as isize);
        for call in [&BEGIN, &CLEAR, &MADE, &READ] {
            assert_eq!((call.old[0], named(call.at, &call.old)), (0xE8, call.to));
        }
        for (at, code, global) in COUNTS {
            assert_eq!(named(at, code), global);
        }
    }

    #[test]
    fn the_players_program_has_those_places() {
        let Some(file) = super::super::mapped::program() else { return };
        for (at, code) in [&BEGIN, &CLEAR, &MADE, &READ].map(|c| (c.at, &c.old[..])).into_iter().chain(COUNTS.map(|(at, code, _)| (at, code))) {
            assert_eq!(super::super::mapped::code(&file, at, code.len()), Some(code), "+{at:#x}");
        }
    }
}
