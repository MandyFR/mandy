//! The effects on the title's sound buses (`LEONIDA_SOUND_EFFECTS`).
//!
//! A bus has 36 places for effects (an echo, a filter). Some are put there for good; others come and go, and one may be
//! taken off and put back. The title's orders for them are made for 30 pictures a second: with many more, an order to
//! free an effect can come before one that still uses it. A bus then had an effect whose memory was given back
//! (the title ended in its sound, very rarely), or lost the one it keeps for good, and its echo until the next start.
//!
//! Each effect is followed here: one that lasts is taken off but never freed, and one that was freed is not put back,
//! so that the bus is without it.
//!
//! On by default: all else goes on to the title's own functions. `LEONIDA_SOUND_EFFECTS=0` (or `off`) leaves its code.
// Adapted: see docs/credits.md.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(bus, place, frees)`: the effect of a place is taken off, and freed if it says so.
const TAKES_OFF: (usize, Code) = (0x7_ACD0, Code::new(6, 0x8f01_0f00_e3b4_ee83));
/// `(bus, place, effect, channels, begins)`: an effect is put there, begun first if it is new.
const PUTS: (usize, Code) = (0x7_BAA0, Code::new(5, 0x46f5_a6ae_9142_c3da));
/// `(bus, place, effect, channels)`: one is put there that stays.
const PUTS_FOR_GOOD: (usize, Code) = (0x196_B920, Code::new(8, 0x0c01_2e7f_c02b_6c83));
/// More of the three, compared before any is changed.
const KNOWN: [(usize, Code); 4] = [
    (TAKES_OFF.0, Code::new(44, 0x61c1_f750_6477_ea6e)),
    (PUTS.0, Code::new(38, 0x1d13_962c_d2c6_f028)),
    (PUTS_FOR_GOOD.0, Code::new(23, 0xf65f_7611_e633_c454)),
    (PUTS_FOR_GOOD.0 + 0x20, Code::new(44, 0xf5b4_4caf_8dd9_1d03)),
];

/// The places of a bus, and where they begin in it.
const PLACES: usize = 36;
const EFFECTS: usize = 0x508;

/// The three functions as they were.
static THE_TITLES: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
/// How many times one that lasts was kept, and one that was freed left out.
static DID: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The effects there are: those that last, and those taken off a bus that may come back.
#[derive(Default)]
struct Alive {
    lasting: BTreeSet<usize>,
    aside: BTreeSet<usize>,
}

static ALIVE: Mutex<Alive> = Mutex::new(Alive { lasting: BTreeSet::new(), aside: BTreeSet::new() });

impl Alive {
    /// `effect` is taken off a bus; `frees`: the title means to free it. Whether it may.
    fn taken_off(&mut self, effect: usize, frees: bool) -> bool {
        let lasts = self.lasting.contains(&effect);
        if !frees && !lasts {
            self.aside.insert(effect);
        }
        frees && !lasts
    }

    /// `effect` is put on a bus, new if it `begins`. Whether there still is such a one.
    fn put(&mut self, effect: usize, begins: bool) -> bool {
        let aside = self.aside.remove(&effect);
        begins || aside || self.lasting.contains(&effect)
    }
}

fn alive<R>(f: impl FnOnce(&mut Alive) -> R) -> R {
    f(&mut ALIVE.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Counted, and said at the first, the second, the fourth and so on.
fn did(which: usize, what: &str) {
    let times = DID[which].fetch_add(1, Ordering::Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::info!(times, "sound effects: {what}");
    }
}

extern "system" fn takes_off(bus: usize, place: i32, frees: u8) {
    let at = usize::try_from(place).ok().filter(|&p| p < PLACES).map(|p| bus + EFFECTS + 8 * p);
    // SAFETY: a place of the title's own bus, which its function reads next.
    let effect = at.map_or(0, |at| unsafe { (at as *const usize).read_volatile() });
    let may = effect == 0 || alive(|a| a.taken_off(effect, frees != 0));
    if frees != 0 && !may {
        did(0, "one that stays on its bus was to be freed, and was kept");
    }
    // SAFETY: what the detour stored before this could be reached: the function as it was, of this signature.
    let title: extern "system" fn(usize, i32, u8) = unsafe { std::mem::transmute(THE_TITLES[0].load(Ordering::Acquire)) };
    title(bus, place, if may { frees } else { 0 });
}

extern "system" fn puts(bus: usize, place: i32, effect: usize, channels: usize, begins: u8) {
    let there = effect == 0 || alive(|a| a.put(effect, begins != 0));
    if !there {
        did(1, "one that was freed was to be put on a bus, and was left out");
    }
    // SAFETY: as in `takes_off`. (With no effect the title's function does nothing.)
    let title: extern "system" fn(usize, i32, usize, usize, u8) = unsafe { std::mem::transmute(THE_TITLES[1].load(Ordering::Acquire)) };
    title(bus, place, if there { effect } else { 0 }, channels, begins);
}

extern "system" fn puts_for_good(bus: usize, place: i32, effect: usize, channels: u32) {
    if effect != 0 {
        alive(|a| a.lasting.insert(effect));
    }
    // SAFETY: as in `takes_off`.
    let title: extern "system" fn(usize, i32, usize, u32) = unsafe { std::mem::transmute(THE_TITLES[2].load(Ordering::Acquire)) };
    title(bus, place, effect, channels);
}

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    for (rva, code) in KNOWN {
        // SAFETY: the caller's: code of this image, only read.
        if unsafe { code.read(base + rva) }.is_none() {
            return Err(format!("title+{rva:#x} is not the code this is for"));
        }
    }
    // (In this order: one that lasts is known before anything can free it, and what is taken off before it is put back.)
    let hooks = [
        (PUTS_FOR_GOOD, puts_for_good as *const () as usize, &THE_TITLES[2]),
        (TAKES_OFF, takes_off as *const () as usize, &THE_TITLES[0]),
        (PUTS, puts as *const () as usize, &THE_TITLES[1]),
    ];
    for ((rva, code), hook, title) in hooks {
        // SAFETY: functions of this exact image, compared first, of the same signatures; no title code runs yet.
        unsafe { leonida_loader::detour(base + rva, &code, &[], hook, title) }.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Follows the effects of the title of build `blake3_hex` at `base`, unless the switch has turned it off. Call before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SOUND_EFFECTS") {
        tracing::info!("sound effects: freed as the title does (LEONIDA_SOUND_EFFECTS)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("sound effects: none is freed while a bus keeps it, and none is put back once freed"),
        Err(e) => tracing::warn!("sound effects: left as the title has them: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_that_lasts_is_never_freed_and_one_that_was_freed_does_not_come_back() {
        let mut a = Alive::default();
        // One that comes and goes: put there, taken off, put back, freed.
        assert!(a.put(0x10, true));
        assert!(!a.taken_off(0x10, false), "only taken off");
        assert!(a.put(0x10, false), "it may come back");
        assert!(a.taken_off(0x10, true), "freed");
        assert!(!a.put(0x10, false), "gone");
        // Its memory is another's now.
        assert!(a.put(0x10, true));
        // One that lasts.
        a.lasting.insert(0x20);
        assert!(!a.taken_off(0x20, true));
        assert!(a.put(0x20, false) && !a.taken_off(0x20, false) && a.put(0x20, false));
        assert!(a.aside.is_empty());
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_three_are_the_titles_and_begin_with_whole_instructions() {
        use iced_x86::{Decoder, DecoderOptions, FlowControl};
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for (rva, code) in KNOWN {
            assert!(code.is(bytes(rva, code.length())), "title+{rva:#x}");
        }
        for (rva, code) in [TAKES_OFF, PUTS, PUTS_FOR_GOOD] {
            assert!(code.is(bytes(rva, code.length())), "title+{rva:#x}");
            let mut len = 0;
            for i in Decoder::with_ip(64, bytes(rva, 32), rva as u64, DecoderOptions::NONE).iter() {
                if len >= code.length() {
                    break;
                }
                assert!(i.flow_control() == FlowControl::Next && !i.is_ip_rel_memory_operand(), "title+{rva:#x}");
                len += i.len();
            }
            assert!(len == code.length() && len >= 5, "title+{rva:#x}");
        }
    }
}
