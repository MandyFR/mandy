//! What is streamed in close by, and the things that stand about, fade in instead of standing there at once.
//!
//! A newly loaded object begins with no opacity where its level's bit stands in a mask (+0x9df7330), and gains a fifth of it a frame (+0x2628250). The
//! engine clears the mask in every frame, so nothing ever fades. Here the bits of the nearest level and of props are set, and a fade lasts fifteen
//! frames. The levels between stay as they were: a coarse road or wall would show through the one that takes its place.
//!
//! `LEONIDA_NATIVE_FADE_IN=0`: as it was. (origin: NOTICE.md)

use super::patch_pair;

const SWITCH: &str = "LEONIDA_NATIVE_FADE_IN";
const NEAR: u8 = 1 << 0;
const PROPS: u8 = 1 << 5;

/// A place, the engine's bytes there and ours.
type Site = (usize, &'static [u8], &'static [u8]);
/// `mov dword [mask], 0`.
const MASK: Site = (0x3E5_7175, &[0xC7, 0x05, 0xB1, 0x01, 0xFA, 0x05, 0, 0, 0, 0], &[0xC7, 0x05, 0xB1, 0x01, 0xFA, 0x05, NEAR | PROPS, 0, 0, 0]);
/// `add ecx, 51`: what the opacity of 255 gains in a frame.
const STEP: Site = (0x262_865B, &[0x83, 0xC1, 0x33], &[0x83, 0xC1, 0x11]);

/// Both or none. Where a mod has changed one of the places, its change stays.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    if !super::enabled(SWITCH) {
        tracing::info!("the engine: what is streamed in stands there at once ({SWITCH}=0)");
        return;
    }
    let sites = [STEP, MASK];
    // SAFETY: by contract; both are compared before either is changed.
    let done = unsafe {
        patch_pair::apply(base, "the fade of what is streamed in", sites.map(|(at, old, _)| (at, old)), |i, at, old| {
            leonida_native_loader::patch(at, old, sites[i].2).map_err(|e| e.to_string())
        })
    };
    // (It says itself that they are in place, or which was another.)
    if let Err(why) = done {
        tracing::warn!("the engine: the fade of what is streamed in: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_ends_at_full_opacity_and_has_two_levels() {
        assert_eq!(MASK.2[6..], [0b10_0001, 0, 0, 0]);
        assert_eq!((STEP.1[2] as u32 * 5, STEP.2[2] as u32 * 15), (255, 255));
        // Nothing but the numbers is another.
        assert_eq!((&MASK.1[..6], &STEP.1[..2]), (&MASK.2[..6], &STEP.2[..2]));
        assert_eq!(MASK.0 + MASK.1.len() + u32::from_le_bytes(MASK.1[2..6].try_into().unwrap()) as usize, 0x9DF_7330);
    }

    #[test]
    fn the_games_program_has_both_places() {
        let Some(file) = super::super::mapped::program() else { return };
        for (at, old, _) in [STEP, MASK] {
            assert_eq!(super::super::mapped::code(&file, at, old.len()), Some(old), "+{at:#x}");
        }
    }

    #[test]
    fn both_places_change_or_neither() {
        let mut image = vec![0u8; MASK.0 + MASK.1.len()];
        let base = image.as_mut_ptr() as usize;
        let now = |(at, old, _): Site| (0..old.len()).map(|i| unsafe { ((base + at + i) as *const u8).read_volatile() }).collect::<Vec<_>>();
        let put = |at: usize, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len()) };
        for (at, old, _) in [STEP, MASK] {
            put(at, old);
        }
        for odd in [STEP, MASK] {
            put(odd.0, &[odd.1[0] ^ 1]);
            // SAFETY: an image of the test's own, which nobody runs.
            unsafe { install(base) };
            put(odd.0, &odd.1[..1]);
            assert!([STEP, MASK].iter().all(|&site| now(site) == site.1));
        }
        // SAFETY: as above.
        unsafe { install(base) };
        assert!([STEP, MASK].iter().all(|&site| now(site) == site.2));
    }
}
