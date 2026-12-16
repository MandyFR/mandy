//! Reads of title memory in place, without a call into the system (x86_64
//! builds), where we know the pages are readable before touching them.
//!
//! A refresh reads title memory through the kernel
//! (`crate::host::copy_mapped`, `ReadProcessMemory` of our own process) so
//! that a page that is not there (the runtime remapping it, a streamed
//! texture's missing mips) makes the read fail instead of faulting. That is
//! a system call per range: 19,592 a frame in the refresh phase of one run,
//! 75.9 ms with their bytes, and under Wine each one also takes the lock
//! over the process's memory map.
//!
//! Here the bytes are copied by one `rep movsb`, only where the source is
//! known readable from our own notes, decided before the copy
//! (`crate::watch::read_only_why`): every 64 KiB block of the range is
//! view memory we made read-only ourselves and the runtime has not remapped
//! since, and the copy runs while the runtime cannot remap it
//! (`crate::watch::title_memory_reading_now`). Only into memory of ours
//! (`crate::host::read_to`). Anything else (write-watched heaps, whose
//! protection is the title's; blocks open for writing; memory that is no
//! title memory, such as the thread stack beside title memory that one run
//! read through its guard page) goes through the kernel, as before.
//!
//! Two kinds of memory are read in place with the guards not asked:
//! - a range that lies whole in one of the title's heaps committed at their
//!   reservation, the write-combined heap and the coherent heaps
//!   (`crate::regions::in_committed_heap`), with nothing asked at all: the
//!   title makes each with one call that reserves and commits it readable
//!   and writable, the runtime answers the call with plain committed memory
//!   and maps no view into it (`leonida_hle`, `XMemVirtualAlloc`), the
//!   title has no call that changes a protection, and it frees them only as
//!   it ends. Buffer objects' and taken buffers' bytes are read from them
//!   at every close of a lock;
//! - a range that views the runtime mapped show whole
//!   (`crate::titleviews::shown`), asked while the mapping holds still, for
//!   every reader ([`read`] says why such a view is readable).
//!
//! A vectored handler stays as a backstop: an access violation or in-page
//! error at the routine's one copy instruction (or anywhere in the wide
//! copy, [`copy_known_wide`]) sends the thread to the
//! failure return, and the kernel then reads the range. The reads above
//! expect none; one reader relies on it ([`copy_known`] of memory that
//! may be gone). Guard pages and stack overflows are not taken.

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".section .text,\"xr\"",
    ".p2align 4",
    ".globl leonida_read_in_place",
    ".def leonida_read_in_place; .scl 2; .type 32; .endef",
    ".seh_proc leonida_read_in_place",
    "leonida_read_in_place:",
    "push rdi",
    ".seh_pushreg rdi",
    "push rsi",
    ".seh_pushreg rsi",
    ".seh_endprologue",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    ".globl leonida_read_in_place_at",
    "leonida_read_in_place_at:",
    "rep movsb",
    "xor eax, eax",
    "pop rsi",
    "pop rdi",
    "ret",
    ".globl leonida_read_in_place_fault",
    "leonida_read_in_place_fault:",
    "mov eax, 1",
    "pop rsi",
    "pop rdi",
    "ret",
    ".seh_endproc",
    // The wide copy ([`copy_known_wide`]): a leaf, no stack use. `rcx`
    // destination, `rdx` source, `r8` length.
    ".p2align 4",
    ".globl leonida_copy_wide",
    ".def leonida_copy_wide; .scl 2; .type 32; .endef",
    ".seh_proc leonida_copy_wide",
    "leonida_copy_wide:",
    ".seh_endprologue",
    "mov rax, r8",
    ".globl leonida_copy_wide_at",
    "leonida_copy_wide_at:",
    "cmp rax, 256",
    "jb 30f",
    "mov r10, rcx",
    "neg r10",
    "and r10, 31",
    "jz 40f",
    "sub rax, r10",
    "test r10b, 1",
    "jz 22f",
    "movzx r9d, byte ptr [rdx]",
    "mov byte ptr [rcx], r9b",
    "add rdx, 1",
    "add rcx, 1",
    "22:",
    "test r10b, 2",
    "jz 23f",
    "movzx r9d, word ptr [rdx]",
    "mov word ptr [rcx], r9w",
    "add rdx, 2",
    "add rcx, 2",
    "23:",
    "test r10b, 4",
    "jz 24f",
    "mov r9d, dword ptr [rdx]",
    "mov dword ptr [rcx], r9d",
    "add rdx, 4",
    "add rcx, 4",
    "24:",
    "test r10b, 8",
    "jz 25f",
    "mov r9, qword ptr [rdx]",
    "mov qword ptr [rcx], r9",
    "add rdx, 8",
    "add rcx, 8",
    "25:",
    "test r10b, 16",
    "jz 40f",
    "vmovdqu xmm0, xmmword ptr [rdx]",
    "vmovdqu xmmword ptr [rcx], xmm0",
    "add rdx, 16",
    "add rcx, 16",
    "jmp 40f",
    "30:",
    "cmp rax, 128",
    "jb 50f",
    ".p2align 4",
    "40:",
    "vmovdqu ymm0, ymmword ptr [rdx]",
    "vmovdqu ymm1, ymmword ptr [rdx + 32]",
    "vmovdqu ymm2, ymmword ptr [rdx + 64]",
    "vmovdqu ymm3, ymmword ptr [rdx + 96]",
    "vmovdqu ymmword ptr [rcx], ymm0",
    "vmovdqu ymmword ptr [rcx + 32], ymm1",
    "vmovdqu ymmword ptr [rcx + 64], ymm2",
    "vmovdqu ymmword ptr [rcx + 96], ymm3",
    "add rdx, 128",
    "add rcx, 128",
    "sub rax, 128",
    "cmp rax, 128",
    "jae 40b",
    "50:",
    "test al, 64",
    "jz 52f",
    "vmovdqu ymm0, ymmword ptr [rdx]",
    "vmovdqu ymm1, ymmword ptr [rdx + 32]",
    "vmovdqu ymmword ptr [rcx], ymm0",
    "vmovdqu ymmword ptr [rcx + 32], ymm1",
    "add rdx, 64",
    "add rcx, 64",
    "52:",
    "test al, 32",
    "jz 53f",
    "vmovdqu ymm0, ymmword ptr [rdx]",
    "vmovdqu ymmword ptr [rcx], ymm0",
    "add rdx, 32",
    "add rcx, 32",
    "53:",
    "test al, 16",
    "jz 54f",
    "vmovdqu xmm0, xmmword ptr [rdx]",
    "vmovdqu xmmword ptr [rcx], xmm0",
    "add rdx, 16",
    "add rcx, 16",
    "54:",
    "test al, 8",
    "jz 55f",
    "mov r9, qword ptr [rdx]",
    "mov qword ptr [rcx], r9",
    "add rdx, 8",
    "add rcx, 8",
    "55:",
    "test al, 4",
    "jz 56f",
    "mov r9d, dword ptr [rdx]",
    "mov dword ptr [rcx], r9d",
    "add rdx, 4",
    "add rcx, 4",
    "56:",
    "test al, 2",
    "jz 57f",
    "movzx r9d, word ptr [rdx]",
    "mov word ptr [rcx], r9w",
    "add rdx, 2",
    "add rcx, 2",
    "57:",
    "test al, 1",
    "jz 58f",
    "movzx r9d, byte ptr [rdx]",
    "mov byte ptr [rcx], r9b",
    "58:",
    ".globl leonida_copy_wide_end",
    "leonida_copy_wide_end:",
    "vzeroupper",
    "xor eax, eax",
    "ret",
    ".globl leonida_copy_wide_fault",
    "leonida_copy_wide_fault:",
    "vzeroupper",
    "mov eax, 1",
    "ret",
    ".seh_endproc",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    /// Copies `len` bytes from `src` to `dst`; 0 if done, 1 if a page
    /// faulted (part of `dst` may be written).
    fn leonida_read_in_place(dst: *mut u8, src: *const u8, len: usize) -> u32;
    /// The copy instruction, and where a fault in it goes on.
    static leonida_read_in_place_at: u8;
    static leonida_read_in_place_fault: u8;
    /// As [`leonida_read_in_place`], with 32-byte moves in a loop of 128
    /// bytes, the destination brought to a 32-byte line first from 256
    /// bytes on. Needs AVX2. `[src, src + len)` and `[dst, dst + len)` do
    /// not overlap.
    fn leonida_copy_wide(dst: *mut u8, src: *const u8, len: usize) -> u32;
    /// Its instructions that touch memory, `[at, end)`, and where a fault
    /// in them goes on.
    static leonida_copy_wide_at: u8;
    static leonida_copy_wide_end: u8;
    static leonida_copy_wide_fault: u8;
}

#[cfg(target_arch = "x86_64")]
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched and the
        // faulting thread's context.
        unsafe {
            let r = &*(*info).ExceptionRecord;
            let code = r.ExceptionCode;
            if code != EXCEPTION_ACCESS_VIOLATION as NTSTATUS && code != EXCEPTION_IN_PAGE_ERROR as NTSTATUS {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            let context = &mut *(*info).ContextRecord;
            let rip = context.Rip as usize;
            // The wide copy: any of its instructions that touch memory.
            if rip >= std::ptr::addr_of!(leonida_copy_wide_at) as usize && rip < std::ptr::addr_of!(leonida_copy_wide_end) as usize {
                context.Rip = std::ptr::addr_of!(leonida_copy_wide_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            if rip != std::ptr::addr_of!(leonida_read_in_place_at) as usize {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            // Not expected (the source is known readable, the destination
            // is ours): the kernel reads the range, as it would have.
            context.Rip = std::ptr::addr_of!(leonida_read_in_place_fault) as u64;
            EXCEPTION_CONTINUE_EXECUTION
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler reads the exception and moves only a thread that
    // faulted on our copy instruction to that routine's failure return.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_fault));
    });
}

/// Since the last frame-rate line, reads of title memory that went through
/// the kernel, by why, as (reads, bytes): 0 into title memory (a title
/// buffer copy), 1 unused, 2 the runtime was changing the
/// range's mapping, 3 the guards' lock was held, 4 view memory the guards
/// know but do not hold read-only now, 5 memory the guards do not keep.
pub(crate) static NOT_IN_PLACE: [[std::sync::atomic::AtomicU64; 2]; 6] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; 6];

/// Counts a read the kernel does, `why` as in [`NOT_IN_PLACE`].
pub(crate) fn not_in_place(why: usize, len: usize) {
    NOT_IN_PLACE[why][0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    NOT_IN_PLACE[why][1].fetch_add(len as u64, std::sync::atomic::Ordering::Relaxed);
}

/// How a copy or fill step's first read of title memory went
/// ([`step`]); the index of a row of [`STEPS`].
pub(crate) mod how {
    /// In place: views the runtime mapped show every byte ([`super::read`]).
    pub(crate) const VIEWS: u8 = 0;
    /// In place by the guards' rule (blocks read-only by our hand).
    pub(crate) const GUARDS: u8 = 1;
    /// Done on the card (`host::copy_late`, `host::fill_late`): no
    /// read on the CPU.
    #[cfg(feature = "diagnostics")]
    pub(crate) const CARD: u8 = 2;
    /// Through the kernel: the destination is title memory (a title buffer
    /// copy on the CPU), which is only written through it.
    pub(crate) const TITLE_DST: u8 = 3;
    /// Through the kernel: views do not show every byte and the guards'
    /// rule says no.
    pub(crate) const NOT_SHOWN: u8 = 4;
    /// Through the kernel: the runtime was changing the range's mapping.
    pub(crate) const CHANGING: u8 = 5;
    /// Through the kernel: the copy in place faulted (expected never).
    pub(crate) const FAULTED: u8 = 6;
    /// In place: the source lies whole in a heap of the title's committed
    /// at its reservation, for the run ([`super::read`]).
    pub(crate) const HEAPS: u8 = 7;
    /// No read of title memory (nothing to copy, or a diagnostics copy
    /// mode).
    pub(crate) const NONE: u8 = 8;
    #[cfg(feature = "diagnostics")]
    pub(crate) const N: usize = 9;
}

/// Outside a step.
const NOT_STEP: u8 = u8::MAX;

thread_local! {
    /// In a copy or fill step: [`how::NONE`] until its first read says how
    /// it went; [`NOT_STEP`] outside one.
    static STEP: std::cell::Cell<u8> = const { std::cell::Cell::new(NOT_STEP) };
}

/// While it lives, reads of title memory on this thread are a copy or
/// fill step's ([`step`]).
pub(crate) struct Step(());

impl Step {
    /// How the step's first read went ([`how`]).
    #[cfg(feature = "diagnostics")]
    pub(crate) fn how(&self) -> u8 {
        STEP.with(|s| s.get())
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        STEP.with(|s| s.set(NOT_STEP));
    }
}

/// Reads of title memory on this thread are a copy or fill step's until
/// what it returns is dropped.
pub(crate) fn step() -> Step {
    STEP.with(|s| s.set(how::NONE));
    Step(())
}

/// Notes how a read went, if it is a step's first.
pub(crate) fn step_read(how: u8) {
    STEP.with(|s| {
        if s.get() == how::NONE {
            s.set(how);
        }
    });
}

/// Diagnostics: copy and fill steps since the last line, by producer
/// (`crate::host::StepFrom`) and [`how`] their first read went, as
/// (steps, bytes).
#[cfg(feature = "diagnostics")]
static STEPS: [[[std::sync::atomic::AtomicU64; 2]; how::N]; crate::host::StepFrom::N] =
    [const { [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; how::N] }; crate::host::StepFrom::N];

/// Diagnostics: counts a step of `from` of `len` bytes that went `how`.
#[cfg(feature = "diagnostics")]
pub(crate) fn count_step(from: crate::host::StepFrom, how: u8, len: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    let row = &STEPS[from as usize][usize::from(how).min(how::N - 1)];
    row[0].fetch_add(1, Relaxed);
    row[1].fetch_add(len as u64, Relaxed);
}

/// Diagnostics: the steps' lines, one per producer that made steps, per
/// frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn steps_line(frames: f64) {
    use std::sync::atomic::Ordering::Relaxed;
    for from in crate::host::StepFrom::ALL {
        let r: Vec<[f64; 2]> = STEPS[from as usize]
            .iter()
            .map(|r| [r[0].swap(0, Relaxed) as f64 / frames, r[1].swap(0, Relaxed) as f64 / 1e6 / frames])
            .collect();
        let (steps, mb) = r.iter().fold((0.0, 0.0), |(n, b), r| (n + r[0], b + r[1]));
        if steps == 0.0 {
            continue;
        }
        let kernel: f64 = [how::TITLE_DST, how::NOT_SHOWN, how::CHANGING, how::FAULTED]
            .iter()
            .map(|&h| r[usize::from(h)][0])
            .sum();
        let f = |h: u8| {
            let r = r[usize::from(h)];
            format!("{:.0} ({:.2} MB)", r[0], r[1])
        };
        tracing::debug!(
            "  copy and fill steps per frame, {}: {steps:.0} steps, {mb:.2} MB; in place by the runtime's views {}, \
             by the guards' rule {}, in a heap committed at its reservation {}; on the card {}; through the kernel {kernel:.0}: the destination title memory {}, \
             views not showing every byte {}, the runtime changing the mapping {}, the copy in place faulted {}; \
             no read {}",
            from.name(),
            f(how::VIEWS),
            f(how::GUARDS),
            f(how::HEAPS),
            f(how::CARD),
            f(how::TITLE_DST),
            f(how::NOT_SHOWN),
            f(how::CHANGING),
            f(how::FAULTED),
            f(how::NONE),
        );
    }
}

/// Copies `len` bytes of title memory at `src` to `dst` with the routine's
/// one instruction and nothing asked first: for a source the caller knows
/// committed (the fed heap's memory, `crate::heapfeed`, shown whole by the
/// runtime's views when its card buffer was made, and reserved for the
/// run), or for one that may be gone, where a failed read is the answer
/// (a piece's system copy in the streaming allocator's arena, read by the
/// rectangle expansion at submission: `crate::draw`). False if a page
/// faulted (the vectored handler's backstop; part of `dst` may be
/// written): the caller then reads through the kernel or gives up. `dst`
/// is mapped writable memory of ours of `len` bytes.
pub(crate) fn copy_known(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // SAFETY: `dst` is the caller's mapped writable memory of `len`
        // bytes; a fault reading the source goes to the failure return.
        unsafe { leonida_read_in_place(dst, src, len) == 0 }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

#[cfg(test)]
thread_local! {
    /// [`copy_known_wide`]s made on this thread.
    pub(crate) static WIDE_COPIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// [`copy_known`] by the wide routine: 32-byte moves, 128 bytes a turn,
/// the destination on a 32-byte line from 256 bytes on, for writes into
/// write-combined card memory (plain stores: that memory combines them
/// itself). The caller has asked that the processor has AVX2
/// (`crate::heapfeed`, at the first fill). It never loads from `dst`.
/// Adapted from a GPL-3.0-or-later port (see docs/credits.md).
pub(crate) fn copy_known_wide(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(test)]
    WIDE_COPIES.set(WIDE_COPIES.get() + 1);
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // SAFETY: as `copy_known`; a fault inside the routine, reading or
        // writing, goes to its failure return.
        unsafe { leonida_copy_wide(dst, src, len) == 0 }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

/// Copies `len` bytes of title memory at `src` to `dst` in place; false if
/// it did not (the source is not known readable, the runtime is changing
/// the range's mapping, or reads in place are off): the caller then reads
/// through the kernel. `dst` is mapped writable memory of ours of `len`
/// bytes.
///
/// A source that views the runtime mapped show whole is read in place,
/// whoever reads it. The guards' rule
/// ([`crate::watch::read_only_why`]) knows readable only what they made
/// read-only themselves; memory nothing guards would go to the kernel. A
/// view the runtime mapped and told of (`crate::titleviews::title_memory_view`) is
/// committed (`xmem` commits a reserved section's pages before it tells;
/// under Wine the section is committed whole) and read-write, or read-only
/// by the guards' hand; it stays so until the runtime changes the mapping,
/// which it does only under [`crate::watch::title_memory_remapping`] and
/// after taking the view out of the table
/// ([`crate::watch::title_memory_remapped`]). The read holds
/// [`crate::watch::title_memory_reading_now`] across the question and the
/// copy, so a view found there stays mapped until the bytes are read.
///
/// What it assumes, as the guards do: the title changes view memory's
/// mapping and protection only through the runtime. If not, the copy
/// faults, the vectored handler sends it to the failure return, and the
/// kernel reads the range (counted as "the copy faulted").
pub(crate) fn read(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // A heap the title committed at its reservation: no view of the
        // runtime's, so nothing there is remapped or guarded and neither is
        // asked.
        if crate::regions::in_committed_heap(src as usize, len) {
            // SAFETY: `dst` is the caller's mapped writable memory of `len`
            // bytes; the source is committed readable memory of the
            // title's for the run (a fault goes to the failure return).
            let done = crate::vmcalls::timed(
                || unsafe { leonida_read_in_place(dst, src, len) } == 0,
                |_| crate::vmcalls::Vm::ReadInPlace,
            );
            step_read(if done { how::HEAPS } else { how::FAULTED });
            return done;
        }
        // While the runtime cannot change what the range shows; if it is
        // changing it now, the kernel reads it (and waits for it there).
        let Some(_held) = crate::watch::title_memory_reading_now(src as usize, len) else {
            not_in_place(2, len);
            step_read(how::CHANGING);
            return false;
        };
        // A source that views the runtime mapped show whole, asked while
        // the mapping holds still: a step's or any other reader's.
        let shown = crate::titleviews::shown(src as usize, len);
        let taken = if shown {
            how::VIEWS
        } else {
            // Known readable, asked while the mapping holds still.
            let why = crate::watch::read_only_why(src as usize, len);
            if why != 0 {
                not_in_place(2 + usize::from(why), len);
                step_read(how::NOT_SHOWN);
                return false;
            }
            how::GUARDS
        };
        // SAFETY: `dst` is the caller's mapped writable memory of `len`
        // bytes; the source's pages are committed and read-only by our
        // hand, or shown by views the runtime mapped committed, and stay
        // committed while `_held` is held.
        let done = crate::vmcalls::timed(
            || unsafe { leonida_read_in_place(dst, src, len) } == 0,
            |_| crate::vmcalls::Vm::ReadInPlace,
        );
        step_read(if done { taken } else { how::FAULTED });
        done
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    const PAGE: usize = 4096;

    /// Whole pages of the test's own, the page after them not accessible.
    struct Fenced {
        base: *mut u8,
        pages: usize,
    }

    impl Fenced {
        fn new(pages: usize) -> Self {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
            let all = (pages + 1) * PAGE;
            // SAFETY: new memory of the test's own.
            let base = unsafe { VirtualAlloc(std::ptr::null(), all, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as *mut u8;
            assert!(!base.is_null());
            let mut old = 0;
            // SAFETY: the last page of the memory just made.
            assert!(unsafe { VirtualProtect(base.add(pages * PAGE).cast(), PAGE, PAGE_NOACCESS, &mut old) } != 0);
            Self { base, pages }
        }

        /// Where `len` bytes that end at the page not accessible begin.
        fn ending(&self, len: usize) -> *mut u8 {
            // SAFETY: inside the pages.
            unsafe { self.base.add(self.pages * PAGE - len) }
        }

        fn open(&mut self) -> &mut [u8] {
            // SAFETY: the accessible pages, the test's own.
            unsafe { std::slice::from_raw_parts_mut(self.base, self.pages * PAGE) }
        }
    }

    impl Drop for Fenced {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            // SAFETY: the memory `new` made.
            unsafe { VirtualFree(self.base.cast(), 0, MEM_RELEASE) };
        }
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i.wrapping_mul(131) >> 3) as u8 ^ 0x5C).collect()
    }

    fn has_avx2() -> bool {
        std::arch::is_x86_feature_detected!("avx2")
    }

    #[test]
    fn the_fast_copy_writes_each_byte_asked_and_no_other() {
        if !has_avx2() {
            return;
        }
        let source = pattern(8192);
        let lens = (0..=700).chain([1023, 1024, 1025, 4095, 4096, 4097, 6000]);
        for len in lens {
            for dst_at in (0..40).step_by(if len > 700 { 7 } else { 1 }) {
                let src_at = (dst_at * 5 + len) % 37;
                let mut got = vec![0xEEu8; len + 96];
                let mut want = got.clone();
                want[dst_at..dst_at + len].copy_from_slice(&source[src_at..src_at + len]);
                // SAFETY: both ranges lie in the test's own vectors.
                let failed = unsafe { leonida_copy_wide(got.as_mut_ptr().add(dst_at), source.as_ptr().add(src_at), len) };
                assert_eq!(failed, 0);
                assert!(got == want, "len {len} dst {dst_at} src {src_at}");
            }
        }
    }

    #[test]
    fn the_fast_copy_touches_nothing_past_its_ranges_and_fails_cleanly_past_them() {
        if !has_avx2() {
            return;
        }
        install();
        let mut from = Fenced::new(2);
        let mut to = Fenced::new(2);
        let bytes = pattern(2 * PAGE);
        from.open().copy_from_slice(&bytes);
        let mut ours = vec![0u8; 2 * PAGE + 64];
        for len in (1..=600).chain([1024, 4096, 4097, 8000]) {
            let src = from.ending(len);
            ours.fill(0xEE);
            // SAFETY: the source ends at the page not accessible; a fault goes to the failure return.
            assert_eq!(unsafe { leonida_copy_wide(ours.as_mut_ptr().add(3), src, len) }, 0, "len {len}");
            assert!(ours[3..3 + len] == bytes[2 * PAGE - len..], "len {len}");
            assert!(ours[..3].iter().chain(&ours[3 + len..]).all(|&b| b == 0xEE), "len {len}");
            to.open().fill(0xEE);
            let dst = to.ending(len);
            // SAFETY: the destination ends at the page not accessible.
            assert_eq!(unsafe { leonida_copy_wide(dst, bytes.as_ptr().add(1), len) }, 0, "len {len}");
            let written = to.open();
            assert!(written[2 * PAGE - len..] == bytes[1..1 + len], "len {len}");
            assert!(written[..2 * PAGE - len].iter().all(|&b| b == 0xEE), "len {len}");
            for over in [1, 9, 40] {
                // SAFETY: a read or a write past the pages faults, and the fault goes to the failure return.
                let read_over = unsafe { leonida_copy_wide(ours.as_mut_ptr(), from.ending(len).add(over), len) };
                assert_eq!(read_over, 1, "a read {over} past the source, len {len}");
                // SAFETY: as above.
                let write_over = unsafe { leonida_copy_wide(to.ending(len).add(over), bytes.as_ptr(), len) };
                assert_eq!(write_over, 1, "a write {over} past the destination, len {len}");
            }
        }
        assert!(copy_known_wide(bytes.as_ptr(), ours.as_mut_ptr(), 300) && ours[..300] == bytes[..300]);
        assert!(!copy_known_wide(from.ending(300).wrapping_add(8), ours.as_mut_ptr(), 300), "a fault is the answer false");
    }

    /// The wide copy only stores into its destination (`rcx`): the
    /// destination is card memory the CPU maps, written and never read
    /// (`crate::cardwrite`).
    #[test]
    fn the_wide_copy_never_loads_from_its_destination() {
        let source = include_str!("safecopy.rs").replace("\r\n", "\n");
        let from = source.find("\"leonida_copy_wide_at:\",").expect("the routine's first instruction");
        let to = source.find("\"leonida_copy_wide_end:\",").expect("its last");
        let body = &source[from..to];
        let lines: Vec<&str> = body.lines().map(str::trim).filter(|l| l.contains("[rcx")).collect();
        assert_eq!(lines.len(), 17, "the routine's stores: {lines:?}");
        for line in lines {
            let text = line.trim_start_matches('"');
            let operands = text.split_once(' ').expect("an instruction and its operands").1;
            let first = operands.split(',').next().expect("a first operand");
            assert!(first.contains("[rcx"), "the destination is not the first operand, so it is loaded from: {line}");
            assert!(!operands.split_once(',').expect("two operands").1.contains("[rcx"), "{line}");
        }
        assert_eq!(body.matches("[rdx").count(), 17, "a load from the source for each store");
    }
}
