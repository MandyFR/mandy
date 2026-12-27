//! The phone's photo is taken once its shutter flash has faded, at any frame rate (`leonida_game::hooks::PhotoFlash`,
//! `LEONIDA_PHOTO_FLASH`).
//!
//! The shutter lays a white flash over the phone's picture, whose alpha starts at 0.5 and fades in some 200 ms. The
//! photo is copied from that same picture right after the flash is drawn, some eight **frames** after the press. At the
//! console's 30 frames a second the flash is gone by then. At 50 its alpha is still near 0.13, at 100 it has hardly
//! begun to fade, and every photo keeps a white veil.
//!
//! The call of the copy now goes by here and is left out while the alpha this frame drew is above [`FADED`]. The title
//! asks again each frame until the copy has run, so it runs at the first frame without the flash, as on the console.
//! After [`MOST_FRAMES`] left out in a row it runs all the same.
//!
//! The defect is in the title's own code, which counts frames for a time. On by default. `LEONIDA_PHOTO_FLASH=0` (or
//! `off`) leaves the title's code. Nothing is placed unless the code the table names is there.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::PhotoFlash;

/// An alpha of about one level of 255.
const FADED: f32 = 0.004;
/// A second at 240 frames a second.
const MOST_FRAMES: u32 = 240;

/// The title's copy.
static COPY: AtomicUsize = AtomicUsize::new(0);
/// Copies left out in a row.
static LEFT_OUT: AtomicU32 = AtomicU32::new(0);

/// In place of the copy, which has its arguments in registers this leaves alone: the pass's state is in `rdi`. (Floats of
/// one sign compare as their bits; one below 0 has faded.)
#[unsafe(naked)]
unsafe extern "system" fn once_faded() {
    core::arch::naked_asm!(
        "cmp dword ptr [rdi + {alpha}], {faded}",
        "jle 2f",
        "lock inc dword ptr [rip + {left_out}]",
        "cmp dword ptr [rip + {left_out}], {most}",
        "ja 2f",
        "ret",
        "2:",
        "mov dword ptr [rip + {left_out}], 0",
        "jmp qword ptr [rip + {copy}]",
        alpha = const PhotoFlash::ALPHA,
        faded = const FADED.to_bits(),
        most = const MOST_FRAMES,
        left_out = sym LEFT_OUT,
        copy = sym COPY,
    )
}

/// Has the copy wait in the image at `base` if there is a table for its build and the switch has not turned it off. Call
/// before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_PHOTO_FLASH") {
        tracing::info!("phone: a photo is taken so many frames after the press, as the title has it (LEONIDA_PHOTO_FLASH=0)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.photo_flash) else {
        return;
    };
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if !unsafe { table.colour.stands(base) } {
        tracing::warn!("phone: the photo does not wait for its flash, the title's code is not the one the table names");
        return;
    }
    COPY.store(base + table.copy.target, Ordering::Relaxed);
    // SAFETY: a call of this exact image, compared by the call; what stands in for it returns or goes on into the
    // function it named with every argument as it was; no title code runs yet.
    match unsafe { leonida_loader::call_site(base + table.copy.rva, &table.copy.bytes(), once_faded as *const () as usize) } {
        Ok(()) => tracing::info!("hook: the phone's photo is taken once its flash has faded (LEONIDA_PHOTO_FLASH)"),
        Err(e) => tracing::warn!("phone: the photo does not wait for its flash: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static COPIES: AtomicU32 = AtomicU32::new(0);

    extern "system" fn copy(argument: usize) {
        assert_eq!(argument, 0x1234, "the title's own argument");
        COPIES.fetch_add(1, Ordering::Relaxed);
    }

    /// A frame of the title's pass with the flash at `alpha`: whether the photo is copied.
    #[cfg(windows)]
    fn frame(state: &mut [u32], alpha: f32) -> bool {
        state[PhotoFlash::ALPHA / 4] = alpha.to_bits();
        let before = COPIES.load(Ordering::Relaxed);
        // SAFETY: the test's own code, called as the title's pass calls its copy: aligned, with room for the arguments.
        unsafe {
            std::arch::asm!(
                "push rdi",
                "mov rdi, r10",
                "sub rsp, 0x28",
                "call rax",
                "add rsp, 0x28",
                "pop rdi",
                in("r10") state.as_ptr(),
                in("rax") once_faded as *const () as usize,
                in("rcx") 0x1234usize,
                clobber_abi("system"),
            );
        }
        COPIES.load(Ordering::Relaxed) != before
    }

    /// One test, as both have the counter: at 100 frames a second the photo waits for the flash; a flash that never
    /// fades does not hold it for good.
    #[test]
    #[cfg(windows)]
    fn the_photo_waits_for_the_flash_and_not_for_ever() {
        COPY.store(copy as *const () as usize, Ordering::Relaxed);
        let mut state = vec![0u32; PhotoFlash::ALPHA / 4 + 1];
        let alphas = (0..30).map(|n| 0.5 - 0.5 * n as f32 * 10.0 / 200.0);
        let taken: Vec<f32> = alphas.filter(|&alpha| frame(&mut state, alpha)).collect();
        assert_eq!(taken.len(), 10, "each frame from the one that shows no flash");
        assert!(taken.iter().all(|&alpha| alpha <= FADED));
        assert!(frame(&mut state, 0.0) && frame(&mut state, -0.0));
        let held = (0..=MOST_FRAMES).take_while(|_| !frame(&mut state, 0.5)).count();
        assert_eq!(held as u32, MOST_FRAMES);
        assert!(!frame(&mut state, 0.5), "and counts anew");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_copy_is_called_where_the_table_says() {
        let table = leonida_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.photo_flash)
            .expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let at = |rva, len| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        let colour = at(table.colour.rva, table.colour.entry.length());
        assert!(table.colour.entry.is(colour));
        // (The load's displacement: the colour's four floats, the alpha the last.)
        assert_eq!(colour[4..], (PhotoFlash::ALPHA as u32 - 12).to_le_bytes());
        assert_eq!(at(table.copy.rva, 5), table.copy.bytes());
    }
}
