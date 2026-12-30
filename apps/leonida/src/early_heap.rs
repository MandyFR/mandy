//! Memory of a frame's that is asked for before the title has set its heaps up is waited for (`LEONIDA_EARLY_HEAP`).
//!
//! The title gives each frame five heaps for what lives as long as the frame. It lays them out once, as it starts, one word
//! after the other. A thread of the loading screen can ask for a piece before that: every size is 0 then, nothing fits, and
//! the title stops itself as if the heap were full.
//!
//! Where a piece does not fit, a heap that was never laid out is waited for, 10 s at the most, and the piece asked for again.
//! A heap that is laid out and full stays what it was. Nothing is added where a piece fits, which is every other time.
//!
//! On by default. `LEONIDA_EARLY_HEAP=0` (or `off`) leaves the title's code.
// Adapted: see native/NOTICE.md.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leonida_core::title_code::Code;
use windows_sys::Win32::Foundation::{GetLastError, SetLastError};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The title's function that gives a piece: its size, whether from the top down, whose, the multiple, which heap.
const GIVES: (usize, Code) = (0x3_1E30, Code::new(684, 0x4f05_bca0_d4fc_15c5));
/// Where it goes on when the piece does not fit, from the top down and from the bottom up: the load of the number of the
/// title's own memory of a thread, before the lock its stop takes. Past the lock it is too late to ask again.
const FULL: [(usize, Code); 2] = [(0x3_1F27, Code::new(6, 0xd4fb_4336_e593_08e0)), (0x3_1FFF, Code::new(6, 0x5c4a_38af_c784_e548))];
/// What is loaded there.
const THREADS: usize = 0x6E0_8B2C;
/// Where it works out the piece, with the multiple in `rax` and the tables of [`OFFSETS`] and [`BEGINS`] in `rcx` and `rsi`.
const AGAIN: usize = 0x3_1EC6;

/// A word for each heap, in the order the title fills them: the two ends of what is free, where the heap begins, by how much
/// that is off a multiple, and (three words apart) where each turn begins.
const FREE: usize = 0x77A_E340;
const BEGINS: usize = 0x77A_E310;
const OFFSETS: usize = 0x77A_E2A0;
const TURNS: usize = 0x77A_E1D0;
const HEAPS: std::ops::Range<usize> = 1..6;

const MOST: Duration = Duration::from_secs(10);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// How often a piece was waited for.
static WAITED: AtomicU64 = AtomicU64::new(0);

/// Whether `heap`, whose free ends were read as `free`, was not laid out then and is now.
fn laid_out(base: usize, heap: usize, free: u64, most: Duration) -> bool {
    if base == 0 || free != 0 || !HEAPS.contains(&heap) {
        return false;
    }
    // SAFETY: words of the image at `base`, there for good, which the title writes whole.
    let word = |at: usize| unsafe { AtomicU64::from_ptr((base + at) as *mut u64) }.load(Ordering::Acquire);
    let since = Instant::now();
    // (The turns are the last to be written.)
    while word(TURNS + 24 * heap) == 0 {
        if since.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    word(BEGINS + 8 * heap) != 0 && word(FREE + 8 * heap) != 0
}

/// Asked in the title's place, on the thread that wanted the piece.
extern "system" fn ask_again(heap: usize, free: u64) -> bool {
    // SAFETY: the thread's own number, which the title may still want to read.
    let error = unsafe { GetLastError() };
    let again = laid_out(BASE.load(Ordering::Acquire), heap, free, MOST);
    if again {
        WAITED.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: as above.
    unsafe { SetLastError(error) };
    again
}

/// In place of the load at `AT`: back to [`AGAIN`] if the heap is there now, else the load, and on behind it.
///
/// The title's stack is on 16 bytes there and has room for a call's four words. It keeps the heap's number in `r12`, the free ends
/// it read in `r14` and the multiple in `rdi`; a call leaves all three alone.
#[unsafe(naked)]
unsafe extern "system" fn full<const AT: usize, const DOWN: usize>() {
    core::arch::naked_asm!(
        "mov rcx, r12",
        "mov rdx, r14",
        "call {ask_again}",
        "mov r10, [rip + {base}]",
        "test al, al",
        "jz 2f",
        "lea rcx, [r10 + {offsets}]",
        "lea rsi, [r10 + {begins}]",
        "mov rax, rdi",
        "mov ebp, {down}",
        "add r10, {again}",
        "jmp r10",
        "2:",
        "mov ecx, [r10 + {threads}]",
        "add r10, {behind}",
        "jmp r10",
        ask_again = sym ask_again,
        base = sym BASE,
        offsets = const OFFSETS,
        begins = const BEGINS,
        down = const DOWN,
        again = const AGAIN,
        threads = const THREADS,
        behind = const AT + 6,
    )
}

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    // SAFETY: the caller's: code of this image, only read.
    if unsafe { GIVES.1.read(base + GIVES.0) }.is_none() {
        return Err(format!("title+{:#x} is not the code this is for", GIVES.0));
    }
    let ways = [full::<{ FULL[0].0 }, 1> as *const () as usize, full::<{ FULL[1].0 }, 0> as *const () as usize];
    let near = leonida_loader::near_data(base + GIVES.0, 16).map_err(|e| e.to_string())?;
    // SAFETY: 16 bytes of ours, kept for good.
    unsafe { (near as *mut [usize; 2]).write(ways) };
    BASE.store(base, Ordering::Release);
    for (i, (rva, load)) in FULL.iter().enumerate() {
        let at = base + rva;
        let distance = i32::try_from((near + 8 * i) as i64 - (at + 6) as i64).map_err(|e| e.to_string())?;
        // jmp [rip + distance]: as long as the load.
        let mut jump = [0xFF, 0x25, 0, 0, 0, 0];
        jump[2..].copy_from_slice(&distance.to_le_bytes());
        // SAFETY: one whole instruction, compared; the way it takes does what it did. Each is good without the other.
        unsafe { leonida_loader::patch(at, load, &jump) }.map_err(|e| format!("title+{rva:#x}: {e}"))?;
    }
    Ok(())
}

/// Puts this in the title of build `blake3_hex` at `base`, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_EARLY_HEAP") {
        tracing::info!("early heap: as the title has it (LEONIDA_EARLY_HEAP)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("early heap: a frame's memory asked for before it is laid out is waited for"),
        Err(e) => tracing::warn!("early heap: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    const SIZE: usize = 0x77B_0000;

    fn room() -> usize {
        // SAFETY: a new block, kept for the test's process.
        let base = unsafe { VirtualAlloc(std::ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(base, 0);
        base
    }

    fn write(base: usize, at: usize, word: u64) {
        // SAFETY: a word of the block above.
        unsafe { AtomicU64::from_ptr((base + at) as *mut u64) }.store(word, Ordering::Release);
    }

    #[test]
    fn only_a_heap_that_was_never_laid_out_is_waited_for() {
        let base = room();
        let now = |heap, free| laid_out(base, heap, free, Duration::ZERO);
        for heap in HEAPS {
            assert!(!now(heap, 0), "nothing is there yet");
            write(base, FREE + 8 * heap, 8192 << 32);
            write(base, BEGINS + 8 * heap, 0x1_0000_1000);
            assert!(!now(heap, 0), "not all of it");
            write(base, TURNS + 24 * heap, 0x1_0000_1000);
            assert!(now(heap, 0));
            assert!(!now(heap, 8192) && !now(heap, 1 << 32), "full");
        }
        assert!(!now(0, 0) && !now(6, 0) && !laid_out(0, 1, 0, Duration::ZERO));
    }

    /// The title's own function, from the player's copy (`LEONIDA_GAME_DIR`), asked for pieces before its heaps are there and
    /// after. In a process of its own is not needed: only a copy of it runs.
    #[test]
    fn the_title_s_own_function_gives_the_same_pieces_a_little_later() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let base = room();
        // The function, those it calls, and the multiples it reads.
        for (at, len) in [(0x1000, 0x55C_0000), (0x620_8000, 0x1000)] {
            let from = leonida_core::title_code::in_file(&file, at, len).expect("in the file");
            // SAFETY: inside the block, which nobody else has.
            unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), (base + at) as *mut u8, len) };
        }
        // SAFETY: the copy; nothing of it runs yet.
        unsafe { place(base) }.unwrap();
        // A piece that really does not fit ends here with the number the load gives, not in the title's stop: mov eax, ecx, and to
        // the function's end.
        const NUMBER: u32 = 0xABCD;
        const ENDS: usize = 0x3_20CB;
        for (at, _) in FULL {
            let at = at + 6;
            let mut out = [0x89, 0xC8, 0xE9, 0, 0, 0, 0];
            out[3..].copy_from_slice(&((ENDS as i64 - at as i64 - 7) as i32).to_le_bytes());
            // SAFETY: as above.
            unsafe { ((base + at) as *mut [u8; 7]).write(out) };
        }
        // SAFETY: as above.
        unsafe { ((base + THREADS) as *mut u32).write(NUMBER) };
        // SAFETY: the function's signature; it gives addresses and reads nothing at them.
        let gives: unsafe extern "system" fn(usize, u8, u32, usize, u32) -> usize = unsafe { std::mem::transmute(base + GIVES.0) };

        const AT: u64 = 0x2_1234_5000;
        const BYTES: u64 = 18 << 20;
        for (heap, down) in [(1usize, 1u8), (2, 0)] {
            let lay_out = || {
                write(base, FREE + 8 * heap, BYTES << 32);
                write(base, BEGINS + 8 * heap, AT);
                write(base, TURNS + 24 * heap, AT);
            };
            // SAFETY: the copy, whose heaps are the words above.
            let ask = || unsafe { [gives(2044, down, 4, 1, heap as u32), gives(100, down, 4, 3, heap as u32)] };
            let before = WAITED.load(Ordering::Relaxed);
            lay_out();
            let usual = ask();
            assert_eq!(WAITED.load(Ordering::Relaxed), before, "nothing to wait for");
            assert!(usual.iter().all(|&piece| (AT..AT + BYTES).contains(&(piece as u64))), "{usual:x?}");

            for at in [FREE + 8 * heap, BEGINS + 8 * heap, TURNS + 24 * heap] {
                write(base, at, 0);
            }
            std::thread::scope(|threads| {
                threads.spawn(|| {
                    std::thread::sleep(Duration::from_millis(40));
                    lay_out();
                });
                assert_eq!(ask(), usual, "the same pieces, once it is there");
            });
            assert_eq!(WAITED.load(Ordering::Relaxed), before + 1);

            write(base, FREE + 8 * heap, BYTES << 32 | BYTES);
            assert_eq!(ask(), [NUMBER as usize; 2], "a full heap is none to wait for");
        }
    }
}
