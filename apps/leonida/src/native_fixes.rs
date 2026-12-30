//! What the native engine puts right in the title's own code, for this engine too: the same files, not copies of them. The title is the same program under
//! both, and each of these places is compared before a byte changes.
//!
//! - `uploads`: a job goes on with a list of work that is empty by now, past the end of its thread's stack;
//! - `requests`: a request that is emptied while the title works on it is left alone;
//! - `shared_shader`: a shader the title gives up while a frame still draws with it stays;
//! - `queue_put`: a thread that waits for its turn to put into a queue lets others go first, then sleeps, and no longer keeps the processor from the one it
//!   waits for (`LEONIDA_NATIVE_QUEUE_PUT_YIELD`).
//!
//! `LEONIDA_NATIVE_FIXES=0` leaves all four out.
#![allow(clippy::all, reason = "sources of the native engine, kept to its own rules")]

#[path = "../../../native/crates/leonida-native-pc/src/engine/queue_put.rs"]
mod queue_put;
#[path = "../../../native/crates/leonida-native-pc/src/engine/requests.rs"]
mod requests;
#[path = "../../../native/crates/leonida-native-pc/src/engine/shared_shader.rs"]
mod shared_shader;
#[path = "../../../native/crates/leonida-native-pc/src/engine/uploads.rs"]
mod uploads;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// What those files call to change a place: `old`, compared, becomes `new`. What something else, a mod perhaps, has changed before stays as it is.
///
/// # Safety
/// The program of [`BUILD`] is mapped at `base` and none of its code runs yet; `new` may stand where `old` does.
unsafe fn mend(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    match unsafe { leonida_loader::patch(base + rva, old, new) } {
        Err(leonida_loader::DetourError::OtherCode(_)) => {
            tracing::warn!("native fixes: {what}: the place at +{rva:#x} is not as this build has it (a mod?); it stays so");
            Ok(())
        }
        done => done.map_err(|e| format!("{what} at +{rva:#x}: {e}")),
    }
}

/// As [`mend`], and another's change is an error (the files' tests compare the two).
#[cfg(test)]
unsafe fn change(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: as in `mend`.
    unsafe { leonida_loader::patch(base + rva, old, new) }.map_err(|e| format!("{what} at +{rva:#x}: {e}"))
}

/// Places the four in the image at `base`, if it is the build they are for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    if !leonida_core::switch::on_by_default("LEONIDA_NATIVE_FIXES") {
        tracing::info!("native fixes: left out (LEONIDA_NATIVE_FIXES)");
        return;
    }
    type Fix = unsafe fn(usize) -> Result<(), String>;
    let all: [Fix; 4] = [uploads::install, requests::install, shared_shader::install, queue_put::install];
    let mut placed = 0;
    for fix in all {
        // SAFETY: this exact image (its hash), mapped at `base`; no title code runs yet.
        match unsafe { fix(base) } {
            Ok(()) => placed += 1,
            Err(why) => tracing::warn!("native fixes: {why}; the title's own code stays there"),
        }
    }
    tracing::info!("native fixes: {placed} of {} in place (LEONIDA_NATIVE_FIXES)", all.len());
}

/// Where the native engine's own tests, ignored here, map the program.
#[cfg(test)]
mod mapped {
    pub(super) fn mapped() -> usize {
        panic!("run this one in the native engine's tests")
    }
}

#[cfg(test)]
mod tests {
    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn all_four_find_their_places_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let Some(file) = player_copy() else { return };
        const IMAGE: usize = 0x0B06_D000;
        // SAFETY: memory of our own as large as the image, of which only the pages around the places are filled, and only bytes are changed.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), IMAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) as usize;
            assert_ne!(base, 0);
            for at in [0x24_2000usize, 0x1EC_8000, 0x328_F000, 0x53F_E000] {
                let bytes = in_file(&file, at, 0x1000).expect("in the file");
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len());
            }
            let done = [super::uploads::install(base), super::requests::install(base), super::shared_shader::install(base), super::queue_put::install(base)];
            // (`mend` leaves what it does not know: so the bytes are looked at, too.)
            let first = [0x53F_EB7Busize, 0x1EC_8C2F + 4, 0x328_F9A1].map(|at| *((base + at) as *const u8));
            VirtualFree(base as *mut _, 0, MEM_RELEASE);
            assert_eq!(done, [const { Ok::<(), String>(()) }; 4]);
            assert_eq!(first, [0xFF, 0x4C, 0xEB]);
        }
    }
}
