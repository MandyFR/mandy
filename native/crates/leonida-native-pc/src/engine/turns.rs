//! `LEONIDA_NATIVE_TURNS=SOONER_STAGES,SOONER_MARKS`: these groups of functions ([`super::sooner`]) are ours and the engine's own by turns, so that one run
//! says what they give ([`leonida_core::turns`]). Two runs of a laptop differ by more than all of them together: the first of a row has a cool processor.
//!
//! What is compared, a frame: from one tick of the engine's to the next, the tick alone, and until all of its recording is done. Not for playing: a few
//! bytes of code stand before each of the functions meanwhile, in both turns.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};

use leonida_core::turns::{Compared, SAID_EVERY, WINDOW, now};
use leonida_native_loader::{call_site, callhook, detour_found};

/// Whether ours run in the turn going on.
static NOW: AtomicBool = AtomicBool::new(false);
/// How long the recording of the last frame took (ns).
static RECORDED: AtomicU64 = AtomicU64::new(0);
static COMPARED: Mutex<Option<Compared>> = Mutex::new(None);

fn asked() -> &'static [String] {
    static ASKED: OnceLock<Vec<String>> = OnceLock::new();
    ASKED.get_or_init(|| names(&std::env::var("LEONIDA_NATIVE_TURNS").unwrap_or_default()))
}

fn names(all: &str) -> Vec<String> {
    all.split(',').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect()
}

pub(super) fn wants(switch: &str) -> bool {
    asked().iter().any(|name| name == switch)
}

/// Code that goes on to `ours` while `flag` is not nought and to `own` while it is, and where in it `own` is. It leaves every register, and the flags
/// alone are another's: no function counts on those it is entered with.
fn fork(flag: usize, ours: usize, own: usize) -> (Vec<u8>, usize) {
    let mut c = vec![0x50, 0x48, 0xB8]; // push rax; mov rax, flag
    c.extend((flag as u64).to_le_bytes());
    c.extend([0x80, 0x38, 0x00, 0x58, 0x74, 14]); // cmp byte [rax], 0; pop rax; je own
    for to in [ours, own] {
        c.extend([0xFF, 0x25, 0, 0, 0, 0]); // jmp [rip]
        c.extend((to as u64).to_le_bytes());
    }
    let at = c.len() - 8;
    (c, at)
}

/// Ours stands before the function at `target`, `len` bytes long, or the engine's own, by turns.
///
/// # Safety
/// A whole function of the engine's, none of which runs yet; `ours` takes and leaves what it does.
pub(super) unsafe fn function(target: usize, len: usize, ours: usize) -> Result<(), String> {
    let (code, own_at) = fork(NOW.as_ptr() as usize, ours, 0);
    let stub = callhook::place(target, &code).map_err(|e| e.to_string())?;
    let own = AtomicUsize::new(0);
    // SAFETY: by contract; until the last write nothing comes here.
    unsafe {
        detour_found(target, target + len, stub, &own).map_err(|e| e.to_string())?;
        callhook::patch_bytes(stub + own_at, &[0; 8], &(own.load(Acquire) as u64).to_le_bytes()).map_err(|e| e.to_string())
    }
}

/// The same for one call of the engine's.
///
/// # Safety
/// As [`function`], of the call `old` at `at`.
pub(super) unsafe fn call(at: usize, old: &[u8; 5], ours: usize) -> Result<(), String> {
    let far = i32::from_le_bytes([old[1], old[2], old[3], old[4]]);
    let (code, _) = fork(NOW.as_ptr() as usize, ours, (at + 5).wrapping_add_signed(far as isize));
    let stub = callhook::place(at, &code).map_err(|e| e.to_string())?;
    // SAFETY: by contract.
    unsafe { call_site(at, old, stub) }.map_err(|e| e.to_string())
}

/// All of a frame was recorded `us` after its first job was queued.
pub(super) fn recorded(us: u64) {
    RECORDED.store(us * 1000, Relaxed);
}

/// The engine's `tick`, the next turn begun before it where it is due.
pub(crate) fn timed<T>(tick: impl FnOnce() -> T) -> T {
    if asked().is_empty() {
        return tick();
    }
    let began = now();
    {
        let mut compared = COMPARED.lock().unwrap_or_else(PoisonError::into_inner);
        let c = compared.get_or_insert_default();
        let (on, paired) = c.frame(began, RECORDED.swap(0, Relaxed));
        NOW.store(on, Relaxed);
        if paired && c.pairs.len().is_multiple_of(SAID_EVERY) {
            tracing::info!(
                "turns (LEONIDA_NATIVE_TURNS={}), {} pairs of {WINDOW} frames: {}",
                asked().join(","),
                c.pairs.len(),
                c.said(["a frame", "its tick", "its recording"])
            );
        }
    }
    let done = tick();
    if let Some(c) = COMPARED.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        c.inside = now().saturating_sub(began);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_told_apart() {
        assert_eq!(names(" SOONER_STAGES, SOONER_MARKS,,"), ["SOONER_STAGES", "SOONER_MARKS"]);
        assert!(names("").is_empty());
    }

    extern "system" fn five(a: u64, b: u64) -> u64 {
        a * 5 + b
    }

    extern "system" fn seven(a: u64, b: u64) -> u64 {
        a * 7 + b
    }

    #[test]
    fn the_fork_goes_where_the_flag_says_with_all_that_was_given() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (code, own_at) = fork(FLAG.as_ptr() as usize, seven as *const () as usize, 0);
        let stub = callhook::place(five as *const () as usize, &code).unwrap();
        // SAFETY: our page, which nothing runs yet; both functions have this signature.
        let run = unsafe {
            callhook::patch_bytes(stub + own_at, &[0; 8], &(five as *const () as u64).to_le_bytes()).unwrap();
            std::mem::transmute::<usize, extern "system" fn(u64, u64) -> u64>(stub)
        };
        assert_eq!(run(10, 3), 53);
        FLAG.store(true, Relaxed);
        assert_eq!(run(10, 3), 73);
    }
}
