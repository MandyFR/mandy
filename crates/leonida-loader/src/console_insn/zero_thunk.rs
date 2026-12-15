//! The title's zeroing loop done natively: where its `clzero` first faults,
//! the loop's first two instructions become a call to a thunk that runs the
//! whole loop, so it no longer raises an exception each time it is entered.
//!
//! The title zeroes memory with that loop (`clzero`; `add rax, 40h`; `cmp
//! rax, limit`; `jb` back) all through a frame: on a host without `clzero`
//! (every Intel processor) that was some 37 000 exceptions a second in play
//! on a Core Ultra 7 155H, each a full round trip through the kernel.
//!
//! `clzero` and `add rax, 40h` are 3 and 4 bytes: a 5-byte `call rel32` and
//! a 2-byte NOP take their place and nothing else changes. The thunk zeroes
//! lines and moves RAX until it reaches the limit; the loop's own `cmp` and
//! `jb`, where the call returns, then find it there, set the flags and leave
//! the loop. No thread can stand between the two instructions replaced: no
//! processor without `clzero` runs past it, and the emulation of a site like
//! this always ends after the loop or at its start.
//!
//! The patch itself is [`super::insertq_thunk`]'s: at the fault, in one
//! compare-exchange, remembered before the bytes change, with unwind data;
//! what fails stays emulated. `LEONIDA_PATCH_CLZERO=0` emulates each one.

use super::insertq_thunk::Layout;

/// The switch that turns the patch off.
const SWITCH: &str = "LEONIDA_PATCH_CLZERO";

/// The bytes replaced: `clzero`, then `add rax, 40h` in its short form.
const SITE: [u8; 7] = [0x0F, 0x01, 0xFC, 0x48, 0x83, 0xC0, 0x40];

/// The slot of the thunk for a loop whose limit is the general register
/// numbered `limit`: from RAX on, it zeroes RAX's line and adds 64 to RAX
/// until RAX is not below the limit, once at least. Every other register is
/// left as it was; the flags are not (the loop's `cmp`, run next, sets
/// them). None for a limit in RAX or RSP.
fn layout(limit: usize) -> Option<Layout> {
    if limit > 15 || limit == 0 || limit == 4 {
        return None;
    }
    // The line's address, and zero: two of RCX, RDX and RSI.
    let mut free = [1u8, 2, 6].into_iter().filter(|&r| usize::from(r) != limit);
    let (line, zero) = (free.next()?, free.next()?);
    let l = limit as u8;
    // push line; push zero
    let mut code = vec![0x50 + line, 0x50 + zero];
    // mov line, rax; and line, -64; xor zero, zero
    code.extend_from_slice(&[0x48, 0x8B, 0xC0 | line << 3]);
    code.extend_from_slice(&[0x48, 0x83, 0xE0 | line, 0xC0]);
    code.extend_from_slice(&[0x31, 0xC0 | zero << 3 | zero]);
    let turn = code.len();
    // mov [line + 0 .. 56], zero
    for at in (0..64).step_by(8) {
        code.extend_from_slice(&[0x48, 0x89, 0x40 | zero << 3 | line, at]);
    }
    // add line, 64; add rax, 64; cmp rax, limit; jb turn
    code.extend_from_slice(&[0x48, 0x83, 0xC0 | line, 0x40]);
    code.extend_from_slice(&[0x48, 0x83, 0xC0, 0x40]);
    code.extend_from_slice(&[0x48 | l >> 3, 0x3B, 0xC0 | (l & 7)]);
    let back = turn as i64 - (code.len() as i64 + 2);
    code.extend_from_slice(&[0x72, i8::try_from(back).ok()? as u8]);
    // pop zero; pop line; ret
    code.extend_from_slice(&[0x58 + zero, 0x58 + line]);
    let ret = code.len();
    code.push(0xC3);
    code.resize(code.len().next_multiple_of(4), 0xCC);
    // UNWIND_INFO, version 1: a 2-byte prolog of two pushes
    // (UWOP_PUSH_NONVOL, the last first).
    let unwind = code.len();
    code.extend_from_slice(&[0x01, 2, 2, 0, 2, zero << 4, 1, line << 4]);
    Layout::new(code, ret, unwind)
}

#[cfg(windows)]
pub(super) use host::{configure, counts, patch};

#[cfg(windows)]
mod host {
    use super::super::insertq_thunk;
    use super::{SITE, SWITCH, layout};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

    /// Whether sites are patched (read once, before the title runs).
    static ON: AtomicBool = AtomicBool::new(false);
    /// Loops made calls, and left to emulation (diagnostics).
    static PATCHED: AtomicU64 = AtomicU64::new(0);
    static REFUSED: AtomicU64 = AtomicU64::new(0);

    /// Loops made calls, and left to emulation.
    pub(in super::super) fn counts() -> [u64; 2] {
        [PATCHED.load(Relaxed), REFUSED.load(Relaxed)]
    }

    /// Reads [`SWITCH`] once: on unless it says off.
    pub(in super::super) fn configure() {
        let on = std::env::var_os(SWITCH).is_none() || leonida_core::switch::on(SWITCH);
        ON.store(on, Relaxed);
    }

    /// Replaces the start of the zeroing loop at `at`, its limit the general
    /// register numbered `limit`, with a call to its thunk. Tried once per
    /// site.
    ///
    /// # Safety
    /// `at` is the address of the loop, whose `clzero` the processor ran.
    pub(in super::super) unsafe fn patch(at: u64, limit: usize) {
        if !ON.load(Relaxed) || insertq_thunk::tried(at).is_some() || !insertq_thunk::room() {
            return;
        }
        let mut now = [0u8; SITE.len()];
        // SAFETY: the loop's first bytes, which were decoded there.
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, now.as_mut_ptr(), SITE.len()) };
        let slot = (now == SITE).then(|| layout(limit)).flatten();
        // SAFETY: forwarded from the caller.
        match unsafe { insertq_thunk::patch_site("clzero loop", at, SITE.len(), slot) } {
            Some(true) => PATCHED.fetch_add(1, Relaxed),
            Some(false) => REFUSED.fetch_add(1, Relaxed),
            None => 0,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::layout;

    #[test]
    fn a_limit_in_rax_or_rsp_is_left_to_emulation() {
        assert!(layout(0).is_none());
        assert!(layout(4).is_none());
        assert!(layout(16).is_none());
        for limit in [1, 2, 3, 5, 6, 7, 8, 12, 15] {
            assert!(layout(limit).is_some(), "{limit}");
        }
    }

    /// The unwind data says what the thunk does to the stack: two pushes in
    /// a 2-byte prolog, of the registers its epilog pops.
    #[test]
    fn the_unwind_data_matches_the_prolog() {
        for limit in [1usize, 2, 6, 8] {
            let slot = layout(limit).expect("a thunk");
            let b = &slot.bytes;
            let (line, zero) = (b[0] - 0x50, b[1] - 0x50);
            assert_ne!(usize::from(line), limit);
            assert_ne!(usize::from(zero), limit);
            assert_eq!(b[slot.ret - 2..=slot.ret], [0x58 + zero, 0x58 + line, 0xC3]);
            assert_eq!(b[slot.unwind..slot.unwind + 8], [0x01, 2, 2, 0, 2, zero << 4, 1, line << 4]);
            assert_eq!(b[slot.unwind_ret..slot.unwind_ret + 4], [0x01, 0, 0, 0]);
        }
    }

    /// Runs the thunk natively, as the patched loop calls it, against the
    /// emulated loop's arithmetic: the lines zeroed, RAX, every other
    /// register and the stack pointer.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_thunk_zeroes_the_loops_lines_and_nothing_else() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        // SAFETY: one RWX test page.
        let page = unsafe {
            VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
        } as *mut u8;
        assert!(!page.is_null());
        #[repr(align(64))]
        struct Lines([u8; 64 * 16]);
        // (RAX's offset in the lines, the limit's): whole lines, RAX off its
        // line, a limit inside a line, at RAX and below it (one turn).
        let cases = [(64u64, 64 * 9u64), (64 * 3 + 5, 64 * 7), (128, 64 * 5 + 1), (256, 256), (320, 64), (70, 71)];
        for limit_reg in [1usize, 2, 6, 8, 9, 12, 13, 15] {
            let slot = layout(limit_reg).expect("a thunk");
            // SAFETY: the slot fits the page.
            unsafe { std::ptr::copy_nonoverlapping(slot.bytes.as_ptr(), page, slot.bytes.len()) };
            for (from, to) in cases {
                let mut lines = Box::new(Lines([0xAA; 64 * 16]));
                let base = lines.0.as_mut_ptr() as u64;
                let (start, limit) = (base + from, base + to);
                let want = super::super::zero_loop_run(start, limit, u64::MAX);
                let r = |n: usize, other: u64| if n == limit_reg { limit } else { other };
                let given = [r(1, 0x11), r(2, 0x22), r(6, 0x66), r(8, 0x88), r(9, 0x99), r(12, 0xCC), r(13, 0xDD), r(15, 0xFF)];
                let [mut rcx, mut rdx, mut rsi, mut r8, mut r9, mut r12, mut r13, mut r15] = given;
                let mut rax = start;
                let (rsp_in, rsp_out): (u64, u64);
                // SAFETY: the thunk writes the lines its case names, inside
                // `lines`, uses 16 bytes of stack and returns.
                unsafe {
                    std::arch::asm!(
                        "mov {ri}, rsp",
                        "call {thunk}",
                        "mov {ro}, rsp",
                        thunk = in(reg) page,
                        ri = out(reg) rsp_in, ro = out(reg) rsp_out,
                        inout("rax") rax,
                        inout("rcx") rcx, inout("rdx") rdx, inout("rsi") rsi,
                        inout("r8") r8, inout("r9") r9,
                        inout("r12") r12, inout("r13") r13, inout("r15") r15,
                    );
                }
                assert!(!want.more);
                assert_eq!(rax, want.rax, "RAX from {from} to {to}");
                assert_eq!([rcx, rdx, rsi, r8, r9, r12, r13, r15], given, "registers, limit in {limit_reg}");
                assert_eq!(rsp_out, rsp_in, "stack pointer");
                let first = from as usize / 64 * 64;
                let zeroed = first..first + want.iterations as usize * 64;
                for (i, b) in lines.0.iter().enumerate() {
                    assert_eq!(*b == 0, zeroed.contains(&i), "byte {i} from {from} to {to}");
                }
            }
        }
        // SAFETY: frees the test page.
        unsafe { VirtualFree(page as _, 0, MEM_RELEASE) };
    }
}
