//! What the wheels of a vehicle touch is let go of once (`LEONIDA_WHEEL_CONTACTS`).
//!
//! A vehicle's wheels keep what they touch in an object of its own. One function lets go of it: it reads where the object is, ends it, and only then
//! writes that there is none. The task of the vehicle's physics calls it, and so does whatever freezes a vehicle, as a script does, on another thread and
//! under no lock the two share. Where both had read the address before either was through, the second gave back memory that nobody had any more, and the
//! title stopped itself in its own free (`0x80000003` at `+0x3bf4`).
//!
//! The address is now taken and cleared in one step before the title's function runs: whoever gets it ends the object, and the other finds none.
//!
//! On by default. `LEONIDA_WHEEL_CONTACTS=0` (or `off`) leaves the title's code.
//!
//! Adapted from a GPL-3.0-or-later port (native/NOTICE.md).
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(wheels)`, no result. It begins with `push rsi; push rdi; push rbx; sub rsp, 20h`.
const LET_GO: usize = 0x518_D310;
const ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20];
/// What follows: `mov rax, [rcx+0C0h]; test rax, rax; jne; mov qword [rcx+0C0h], 0`, and how the object is ended: `mov r8, [rax]; mov rsi, rcx; mov rcx, rax;
/// mov edx, 1; call [r8+8]`.
const READS: [u8; 23] =
    [0x48, 0x8B, 0x81, 0xC0, 0, 0, 0, 0x48, 0x85, 0xC0, 0x75, 0x55, 0x48, 0xC7, 0x81, 0xC0, 0, 0, 0, 0, 0, 0, 0];
const ENDS: (usize, [u8; 18]) =
    (0x518_D378, [0x4C, 0x8B, 0x00, 0x48, 0x89, 0xCE, 0x48, 0x89, 0xC1, 0xBA, 0x01, 0, 0, 0, 0x41, 0xFF, 0x50, 0x08]);
/// Where the wheels have the object.
const TOUCHED: usize = 0xC0;

type LetGo = unsafe extern "system" fn(usize);
/// `(object, 1: give its memory back too)`.
type End = unsafe extern "system" fn(usize, u32) -> usize;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Who is at whose wheels, each at a place by its address: only for the count of how often two met.
static AT: [AtomicUsize; 64] = [const { AtomicUsize::new(0) }; 64];
static MET: AtomicU64 = AtomicU64::new(0);

/// In place of [`LET_GO`].
unsafe extern "system" fn let_go(wheels: usize) {
    let at = &AT[(wheels >> 4) % AT.len()];
    if at.swap(wheels, Ordering::AcqRel) == wheels {
        let n = MET.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::info!("wheel contacts: two threads let go of the same vehicle's at once; {n} so far (LEONIDA_WHEEL_CONTACTS)");
        }
    }
    // SAFETY: the title's own call. The wheels have the address at a multiple of eight, and the object its end second in its table, called as the title does.
    unsafe {
        let object = (*((wheels + TOUCHED) as *const AtomicUsize)).swap(0, Ordering::AcqRel);
        if object != 0 {
            let end = *((*(object as *const usize) + 8) as *const usize);
            std::mem::transmute::<usize, End>(end)(object, 1);
        }
        std::mem::transmute::<usize, LetGo>(ORIGINAL.load(Ordering::Acquire))(wheels);
    }
    let _ = at.compare_exchange(wheels, 0, Ordering::AcqRel, Ordering::Relaxed);
}

/// # Safety
/// The program of [`BUILD`] is mapped at `base`, and nothing of it runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    for (at, bytes) in [(LET_GO + ENTRY.len(), &READS[..]), (ENDS.0, &ENDS.1[..])] {
        // SAFETY: in the mapped program.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } != bytes {
            return Err(format!("other code at title+{at:#x}"));
        }
    }
    // SAFETY: a whole function of this build, whose first bytes are compared, with the hook's signature.
    unsafe { leonida_loader::detour(base + LET_GO, &ENTRY, &[], let_go as *const () as usize, &ORIGINAL) }.map_err(|e| e.to_string())
}

/// Puts it in the title of build `blake3_hex` at `base`, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_WHEEL_CONTACTS") {
        tracing::info!("wheel contacts: let go of as the title does (LEONIDA_WHEEL_CONTACTS)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`, and no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!("hook: what a vehicle's wheels touch is let go of once (LEONIDA_WHEEL_CONTACTS)"),
        Err(why) => tracing::warn!("wheel contacts: left as the title has them: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two threads at the same wheels, over and over: one ends the object, once. What goes wrong is counted and told at the end: a thread that stopped in the
    /// middle would leave the other waiting for good. And whatever keeps them, the test is over after [`LONGEST`].
    #[test]
    fn of_two_threads_one_ends_the_object() {
        const TIMES: usize = 2000;
        const LONGEST: std::time::Duration = std::time::Duration::from_secs(30);
        static ENDED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn end(_: usize, with_memory: u32) -> usize {
            // (Without its memory counts as many.)
            ENDED.fetch_add(if with_memory == 1 { 1 } else { 100 }, Ordering::Relaxed)
        }
        /// The title's own as it is: it ends what it finds, and then says that there is none.
        unsafe extern "system" fn title(wheels: usize) {
            // SAFETY: the test's wheels and object.
            unsafe {
                let touched = &*((wheels + TOUCHED) as *const AtomicUsize);
                let object = touched.load(Ordering::Relaxed);
                if object != 0 {
                    std::hint::spin_loop();
                    std::mem::transmute::<usize, End>(*((*(object as *const usize) + 8) as *const usize))(object, 1);
                }
                touched.store(0, Ordering::Relaxed);
            }
        }
        ORIGINAL.store(title as *const () as usize, Ordering::Release);
        // (Kept for good: threads that hang may still look at them when the test is over.)
        let table: &'static [usize; 2] = Box::leak(Box::new([0, end as *const () as usize]));
        let object: &'static usize = Box::leak(Box::new(table.as_ptr() as usize));
        let wheels: &'static [AtomicUsize; 0x20] = Box::leak(Box::new(std::array::from_fn(|_| AtomicUsize::new(0))));
        let both: &'static std::sync::Barrier = Box::leak(Box::new(std::sync::Barrier::new(2)));
        let (says, hears) = std::sync::mpsc::channel();
        for first in [true, false] {
            let says = says.clone();
            std::thread::spawn(move || {
                let mut wrong = 0;
                for _ in 0..TIMES {
                    if first {
                        ENDED.store(0, Ordering::Relaxed);
                        wheels[TOUCHED / 8].store(std::ptr::from_ref(object) as usize, Ordering::Release);
                    }
                    both.wait();
                    // SAFETY: the test's wheels, as long as a vehicle's up to the object.
                    unsafe { let_go(wheels.as_ptr() as usize) };
                    both.wait();
                    if first {
                        wrong += u32::from((ENDED.load(Ordering::Relaxed), wheels[TOUCHED / 8].load(Ordering::Acquire)) != (1, 0));
                    }
                }
                let _ = says.send(wrong);
            });
        }
        let until = std::time::Instant::now() + LONGEST;
        let wrong: u32 = (0..2).map(|_| hears.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).expect("both threads come to their end")).sum();
        assert_eq!(wrong, 0, "of {TIMES} times, those the object was not ended once");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_function_is_the_titles() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for (at, bytes) in [(LET_GO, &ENTRY[..]), (LET_GO + ENTRY.len(), &READS[..]), (ENDS.0, &ENDS.1[..])] {
            assert_eq!(leonida_core::title_code::in_file(&file, at, bytes.len()).expect("in the file"), bytes, "{at:#x}");
        }
    }
}
