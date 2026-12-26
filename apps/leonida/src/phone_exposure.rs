//! The scene's exposure goes on easing when the phone comes out and when it goes away
//! (`leonida_game::hooks::PhoneExposure`, `LEONIDA_PHONE_EXPOSURE`).
//!
//! While the phone is out its script holds one of the title's modifiers of the picture,
//! `spotmeter_phone`, which blurs the scene behind it and meters the exposure for it. Both of the
//! functions scripts change such a modifier with, the one that sets it and the one that clears it, end by
//! writing 3 in a counter. While that is above 0 the title's automatic exposure forgets what it averaged
//! and takes its new target at once, for as many frames: right for a cut to another scene, but here the
//! same scene turns brighter or darker in one frame as the phone comes out, and back as it goes.
//!
//! Around the phone's own two calls the counter gets back what it held ([`eased`]), so the exposure goes to
//! its new target the way it does when the player walks out of the shade. The modifier and its blur are as
//! before, and so is every other request: a script's other modifiers, a change of camera, one that was
//! already under way when the phone came out. A frame that counts the request down in between keeps its
//! count.
//!
//! The defect is in the title's own code, not in how it runs here. On by default.
//! `LEONIDA_PHONE_EXPOSURE=0` (or `off`) leaves the title's jump. Nothing is placed unless both functions,
//! the request they end in and the two places where the exposure reads the counter are the ones the table
//! names.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::PhoneExposure;

/// The title's two functions as they were.
static SET: AtomicUsize = AtomicUsize::new(0);
static CLEAR: AtomicUsize = AtomicUsize::new(0);
static PLACED: OnceLock<(PhoneExposure, usize)> = OnceLock::new();

/// Which of the title's modifiers the phone's is, once it has been set; [`NONE`] before.
static PHONES: AtomicI32 = AtomicI32::new(NONE);
/// The title's word for no modifier.
const NONE: i32 = -1;

/// Which lines have been said: the phone came out, it went away.
static SAID: AtomicU8 = AtomicU8::new(0);

/// Runs `call`, one of the two functions, and for the phone's modifier (`phone`) puts back in `counter` what it held,
/// where it then holds the call's own request.
fn eased<R>(counter: &AtomicU32, phone: bool, call: impl FnOnce() -> R) -> R {
    let held = counter.load(Ordering::Relaxed);
    let result = call();
    if phone {
        let _ = counter.compare_exchange(
            PhoneExposure::REQUEST,
            held,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
    result
}

/// Whether the modifier a script has set, `now`, is the phone's.
fn is_the_phones(now: i32, phones: i32) -> bool {
    now != NONE && now == phones
}

/// The exposure's counter and the modifier scripts have set.
fn state() -> Option<(&'static AtomicU32, &'static AtomicI32)> {
    let (table, base) = PLACED.get()?;
    // SAFETY: two aligned dwords in the data of the title's image, which stays mapped (the table is for it); the title
    // writes them as plain dwords.
    Some(unsafe {
        (
            AtomicU32::from_ptr((base + table.counter) as *mut u32),
            AtomicI32::from_ptr((base + table.modifier) as *mut i32),
        )
    })
}

fn say(which: u8, what: &str) {
    if SAID.fetch_or(which, Ordering::Relaxed) & which == 0 {
        tracing::info!(
            "phone: {what}, and the scene's exposure eases to it (LEONIDA_PHONE_EXPOSURE)"
        );
    }
}

/// In place of the function that sets a script's modifier by its name's hash. No caller reads its result.
extern "system" fn set(name: u32) -> u64 {
    // SAFETY: stored by the detour before this hook can be reached; the title's own function and argument.
    let title: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute(SET.load(Ordering::Acquire)) };
    let Some((counter, modifier)) = state().filter(|_| name == PhoneExposure::PHONE) else {
        return title(name);
    };
    let result = eased(counter, true, || title(name));
    PHONES.store(modifier.load(Ordering::Relaxed), Ordering::Relaxed);
    say(1, "it comes out");
    result
}

/// In place of the function that clears it.
extern "system" fn clear() -> u64 {
    // SAFETY: as in `set`.
    let title: extern "system" fn() -> u64 =
        unsafe { std::mem::transmute(CLEAR.load(Ordering::Acquire)) };
    let phones = PHONES.load(Ordering::Relaxed);
    let Some((counter, _)) =
        state().filter(|(_, now)| is_the_phones(now.load(Ordering::Relaxed), phones))
    else {
        return title();
    };
    let result = eased(counter, true, || title());
    say(2, "it goes away");
    result
}

/// Places both hooks, or neither where any of the code is not the one the table names.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &PhoneExposure, base: usize) -> Result<(), String> {
    // SAFETY: this function's contract.
    if let Some(other) = table.code().iter().find(|f| !unsafe { f.stands(base) }) {
        return Err(format!(
            "title+{:#x} is not the code the table names",
            other.rva
        ));
    }
    let _ = PLACED.set((*table, base));
    for (f, hook, original) in [
        (&table.set, set as *const () as usize, &SET),
        (&table.clear, clear as *const () as usize, &CLEAR),
    ] {
        // SAFETY: a function's entry of whole instructions, compared by the call too; the hook has its signature.
        unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, hook, original) }
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Eases the phone's exposure in the image at `base` if there is a table for its build and the switch has
/// not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_PHONE_EXPOSURE") {
        tracing::info!(
            "phone: the scene's exposure jumps as it comes out, as the title has it (LEONIDA_PHONE_EXPOSURE=0)"
        );
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.phone_exposure) else {
        tracing::warn!(
            "hook: none for this build (the phone's exposure): the scene's exposure jumps as it comes out"
        );
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!(
            "hook: the scene's exposure eases as the phone comes out and goes away (LEONIDA_PHONE_EXPOSURE)"
        ),
        Err(e) => tracing::warn!("phone: {e}; the scene's exposure jumps as it comes out"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: u32 = PhoneExposure::REQUEST;

    fn table() -> PhoneExposure {
        leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD)
            .and_then(|h| h.phone_exposure)
            .expect("the build's entry")
    }

    #[test]
    fn the_phone_s_request_is_taken_back_and_no_other() {
        for (what, phone, held, after_the_call, left) in [
            ("nothing asked for before", true, 0, ASKED, 0),
            ("a cut's request under way", true, 2, ASKED, 2),
            ("another modifier's call", false, 0, ASKED, ASKED),
            (
                "a frame has begun to count it down",
                true,
                0,
                ASKED - 1,
                ASKED - 1,
            ),
        ] {
            let counter = AtomicU32::new(held);
            let result = eased(&counter, phone, || {
                counter.store(after_the_call, Ordering::Relaxed);
                7
            });
            assert_eq!(
                (result, counter.load(Ordering::Relaxed)),
                (7, left),
                "{what}"
            );
        }
    }

    #[test]
    fn only_the_modifier_the_phone_set_is_the_phone_s() {
        assert!(is_the_phones(12, 12));
        assert!(!is_the_phones(13, 12), "a script has set another since");
        assert!(!is_the_phones(12, NONE), "the phone has not been out");
        assert!(!is_the_phones(NONE, NONE), "nothing is set");
    }

    /// The hash is a name's, as those of aiming and of speed (`leonida_game::hooks::NoVignette`).
    #[test]
    fn the_modifier_is_the_phone_s_by_name() {
        let mut hash = 0u32;
        for byte in b"spotmeter_phone" {
            hash = hash.wrapping_add(u32::from(*byte));
            hash = hash.wrapping_add(hash << 10);
            hash ^= hash >> 6;
        }
        hash = hash.wrapping_add(hash << 3);
        hash ^= hash >> 11;
        assert_eq!(hash.wrapping_add(hash << 15), PhoneExposure::PHONE);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said:
    /// both functions store the modifier and end in the request with 3, and it is the exposure's counter that takes it.
    #[test]
    fn both_functions_end_in_the_request_the_exposure_reads() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, Register};
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let t = table();
        let code = |f: &leonida_game::hooks::Function| {
            let bytes = leonida_core::title_code::in_file(&file, f.rva, f.entry.length())
                .expect("in the file");
            Decoder::with_ip(64, bytes, f.rva as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let named = |i: &Instruction| {
            i.is_ip_rel_memory_operand()
                .then(|| i.ip_rel_memory_address() as usize)
        };
        for (whole, entry) in [(&t.set_code, &t.set), (&t.clear_code, &t.clear)] {
            let whole = code(whole);
            assert_eq!(whole[0].ip() as usize, entry.rva);
            assert!(
                whole
                    .iter()
                    .any(|i| named(i) == Some(t.modifier) && i.mnemonic() == Mnemonic::Mov),
                "stores the modifier"
            );
            assert!(
                whole.iter().any(|i| i.op0_register() == Register::ECX
                    && i.immediate32() == PhoneExposure::REQUEST),
                "asks for 3"
            );
            let last = whole.last().expect("code");
            assert_eq!(
                (last.mnemonic(), last.near_branch64() as usize),
                (Mnemonic::Jmp, t.request.rva)
            );
            // What the detour moves is whole instructions, none of them relative.
            let moved = code(entry);
            assert!(
                moved.iter().zip(&whole).all(|(a, b)| a == b)
                    && moved.iter().all(|i| named(i).is_none())
            );
        }
        assert_eq!(named(&code(&t.request)[0]), Some(t.counter));
        assert_eq!(
            code(&t.reads).iter().filter_map(named).collect::<Vec<_>>(),
            [t.counter]
        );
        let down = code(&t.counts_down);
        assert_eq!(
            (down[0].mnemonic(), named(&down[1])),
            (Mnemonic::Dec, Some(t.counter))
        );
    }
}
