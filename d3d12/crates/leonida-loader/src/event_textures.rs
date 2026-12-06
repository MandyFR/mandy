//! The texture block's three replacements of the title's own code, placed together or not at all
//! (`LEONIDA_EVENT_MEMORY`): the pieces' front end (the functions that give a buffer its GPU address or read one), the
//! streaming pager (`crate::event_pager`) and the mips' front end (the functions that name the memory of streamed
//! textures), in this order. The pager alone crashes the title at start, the pieces without it have no arena to take
//! their buffers from, and the mips without it have no handles to give out for the arena's memory.
//!
//! The front ends are in the application (they call the GPU layer, which this crate does not know): it gives them with
//! [`set_front`] before the image is loaded. All the entries of the two front ends and of the pager are compared with
//! the title's bytes before the first is written; when any differs, or a front end is missing, nothing of the three is
//! placed and a line at the info level says why. `LEONIDA_EVENT_PAGER=0` places none of the three (a diagnostic).
//!
//! The pieces' front end replaces the title's creation and lock of buffers whole, and tells the buffer objects of
//! `crate::wcheap_events` what its detours would have told (the creation's and the lock's); those two detours are not
//! placed then ([`placed`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// What the application does for the two front ends.
#[derive(Clone, Copy)]
pub struct Front {
    /// Whether every entry of the two front ends is the title's code as the build's tables name it (nothing is
    /// written); else why not.
    pub check: unsafe fn(base: usize, hash: &blake3::Hash) -> Result<(), String>,
    /// Places the pieces' replacements (after [`Front::check`] answered).
    pub place_pieces: unsafe fn(base: usize),
    /// Places the mips' replacements (after [`Front::check`] answered).
    pub place_mips: unsafe fn(base: usize),
}

static FRONT: OnceLock<Front> = OnceLock::new();
static PLACED: AtomicBool = AtomicBool::new(false);

/// Sets the front ends (once; a later call is ignored). Before the image is loaded.
pub fn set_front(front: Front) {
    let _ = FRONT.set(front);
}

/// Whether the three were placed: the title's creation and lock of buffers are the pieces' replacements then.
pub fn placed() -> bool {
    PLACED.load(Ordering::Acquire)
}

/// Places the pieces' front end, the pager and the mips' front end of the image mapped at `base`, in this order, all or
/// none. Returns whether they are placed. Nothing without `LEONIDA_EVENT_MEMORY`.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !crate::heap_events::asked() {
        return false;
    }
    if !crate::event_pager::pager_wanted() {
        tracing::info!(
            "event memory: the streaming pager, the pieces and the mips are not placed ({}=0): the title's own stay",
            crate::event_pager::EVENT_PAGER_ENV
        );
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("event memory: not the 1.0.2.1 executable; the streaming pager, the pieces and the mips are the title's");
        return false;
    }
    let Some(front) = FRONT.get() else {
        tracing::info!("event memory: the pieces and the mips have no front end here; none of the three replacements is placed");
        return false;
    };
    // SAFETY: the mapped image, its bytes read.
    if let Err(why) = unsafe { (front.check)(base, hash) } {
        tracing::info!("event memory: the pieces or the mips cannot be placed ({why}); the streaming pager, the pieces and the mips stay the title's");
        return false;
    }
    // SAFETY: as above.
    if !unsafe { crate::event_pager::postable(base, hash) } {
        tracing::info!("event memory: the streaming pager cannot be placed; the pieces and the mips stay the title's too");
        return false;
    }
    // SAFETY: the entries compared above; no title code runs yet.
    unsafe {
        (front.place_pieces)(base);
        crate::event_pager::place(base);
        (front.place_mips)(base);
    }
    PLACED.store(true, Ordering::Release);
    tracing::info!("event memory: the pieces, the streaming pager and the mips are placed together (LEONIDA_EVENT_MEMORY)");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Which placements ran, in order: 1 pieces, 3 mips (the pager's own placement is not recorded here).
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static CHECK_ANSWER_OK: AtomicBool = AtomicBool::new(false);

    unsafe fn check(_base: usize, _hash: &blake3::Hash) -> Result<(), String> {
        if CHECK_ANSWER_OK.load(Ordering::Relaxed) { Ok(()) } else { Err("an entry differs".into()) }
    }
    unsafe fn pieces(_base: usize) {
        RAN.store(RAN.load(Ordering::Relaxed) * 10 + 1, Ordering::Relaxed);
    }
    unsafe fn mips(_base: usize) {
        RAN.store(RAN.load(Ordering::Relaxed) * 10 + 3, Ordering::Relaxed);
    }

    /// The build's hash as far as the code reads it (its first eight bytes); the rest is arbitrary.
    fn build_hash() -> blake3::Hash {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&[0xb9, 0x9f, 0x87, 0x6b, 0x74, 0xd4, 0xa7, 0x7f]);
        blake3::Hash::from_bytes(bytes)
    }

    /// Nothing of the three is placed when a single entry differs, whichever front it is in, and `placed` stays false.
    /// A synthetic image of zeros stands for the title's (no game file): none of its entries is a prologue of the
    /// tables. (The order pieces, pager, mips of a placement that goes through needs the title's real bytes at the
    /// tables' addresses: not tested here.)
    ///
    /// The switch is read once per process and the other tests of the crate must not see it set, so the checks run in a
    /// child process of this test binary ([`inner`]).
    #[test]
    fn nothing_is_placed_when_one_entry_differs() {
        let me = std::env::current_exe().expect("this test binary");
        let out = std::process::Command::new(me)
            .args(["--exact", "event_textures::tests::inner", "--ignored", "--test-threads=1"])
            .env(crate::heap_events::EVENT_MEMORY_ENV, "1")
            .output()
            .expect("the child process runs");
        // The child ran the one check: a filter that matched nothing also exits with success.
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "the child process did not run exactly 1 test:
{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(
            out.status.success(),
            "the checks failed:
{}
{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore = "runs in a child process of nothing_is_placed_when_one_entry_differs, with the switch set"]
    fn inner() {
        assert!(crate::heap_events::asked(), "the switch is set in the child process");
        set_front(Front { check, place_pieces: pieces, place_mips: mips });
        let hash = build_hash();
        let image = vec![0u8; 0x500_1000];
        let base = image.as_ptr() as usize;

        // A front end that finds a difference: nothing is written, nothing runs.
        CHECK_ANSWER_OK.store(false, Ordering::Relaxed);
        // SAFETY: `base` is a readable image as long as the table's addresses; no title code runs.
        assert!(!unsafe { place(base, &hash) });
        assert_eq!(RAN.load(Ordering::Relaxed), 0, "no front end placed anything");
        assert!(!placed());

        // The front ends agree and the pager's entries differ (all zeros): still none of the three.
        CHECK_ANSWER_OK.store(true, Ordering::Relaxed);
        // SAFETY: as above.
        assert!(!unsafe { place(base, &hash) });
        assert_eq!(RAN.load(Ordering::Relaxed), 0, "the pieces and the mips wait for the pager's entries too");
        assert!(!placed());

        // Another build: nothing either.
        // SAFETY: as above.
        assert!(!unsafe { place(base, &blake3::Hash::from_bytes([0; 32])) });
        assert_eq!(RAN.load(Ordering::Relaxed), 0);
    }
}
