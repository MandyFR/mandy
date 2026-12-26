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
//! With `LEONIDA_GUEST_READ_FAST` (on by default) the copy is an AVX2
//! routine for every length instead (ported from a GPL-3.0 port, see
//! docs/credits.md): the destination is brought to a 32 byte boundary by
//! heads of 1, 2, 4, 8 and 16 bytes, 4 x 32 bytes are moved a turn and the
//! tail by halving sizes, where `rep movsb` pays its start-up cost on each of
//! the small reads that make most of the calls.
//!
//! A vectored handler stays as a backstop: an access violation or in-page
//! error at the routine's one copy instruction (or anywhere in the wide
//! copy, [`copy_known_wide`]) sends the thread to the
//! failure return, and the kernel then reads the range. The reads above
//! expect none; one reader relies on it ([`copy_known`] of memory that
//! may be gone). A guard page met by the copy (another thread's stack,
//! where a wrong address can land): the kernel takes the guard off as it
//! raises the exception, so the handler puts it back on that page and
//! sends the copy to its own return ([`InPlace::Guard`]), and the reader
//! does not ask the kernel for that range. Stack overflows are not taken.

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
    ".globl leonida_read_in_place_guard",
    "leonida_read_in_place_guard:",
    "mov eax, 2",
    "pop rsi",
    "pop rdi",
    "ret",
    ".seh_endproc",
    ".p2align 4",
    ".globl leonida_read_in_place_fast",
    ".def leonida_read_in_place_fast; .scl 2; .type 32; .endef",
    ".seh_proc leonida_read_in_place_fast",
    "leonida_read_in_place_fast:",
    ".seh_endprologue",
    "mov rax, r8",
    ".globl leonida_read_in_place_fast_at",
    "leonida_read_in_place_fast_at:",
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
    ".globl leonida_read_in_place_fast_end",
    "leonida_read_in_place_fast_end:",
    "vzeroupper",
    "xor eax, eax",
    "ret",
    ".globl leonida_read_in_place_fast_fault",
    "leonida_read_in_place_fast_fault:",
    "vzeroupper",
    "mov eax, 1",
    "ret",
    ".globl leonida_read_in_place_fast_guard",
    "leonida_read_in_place_fast_guard:",
    "vzeroupper",
    "mov eax, 2",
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
    // The wide comparison ([`same_known`]): a leaf, no stack use, loads
    // only. `rcx` and `rdx` the ranges, `r8` their length, of whole turns.
    ".p2align 5",
    ".globl leonida_same_wide",
    ".def leonida_same_wide; .scl 2; .type 32; .endef",
    ".seh_proc leonida_same_wide",
    "leonida_same_wide:",
    ".seh_endprologue",
    "xor eax, eax",
    ".globl leonida_same_wide_at",
    "leonida_same_wide_at:",
    "72:",
    "cmp rax, r8",
    "jae 73f",
    "vmovdqu ymm0, ymmword ptr [rcx + rax]",
    "vmovdqu ymm1, ymmword ptr [rcx + rax + 32]",
    "vmovdqu ymm2, ymmword ptr [rcx + rax + 64]",
    "vmovdqu ymm3, ymmword ptr [rcx + rax + 96]",
    "vpxor ymm0, ymm0, ymmword ptr [rdx + rax]",
    "vpxor ymm1, ymm1, ymmword ptr [rdx + rax + 32]",
    "vpxor ymm2, ymm2, ymmword ptr [rdx + rax + 64]",
    "vpxor ymm3, ymm3, ymmword ptr [rdx + rax + 96]",
    "vpor ymm0, ymm0, ymm1",
    "vpor ymm2, ymm2, ymm3",
    "vpor ymm0, ymm0, ymm2",
    "vptest ymm0, ymm0",
    "jnz 73f",
    "add rax, 128",
    "jmp 72b",
    "73:",
    ".globl leonida_same_wide_end",
    "leonida_same_wide_end:",
    "vzeroupper",
    "ret",
    ".globl leonida_same_wide_fault",
    "leonida_same_wide_fault:",
    "vzeroupper",
    "mov rax, -1",
    "ret",
    ".seh_endproc",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    /// Copies `len` bytes from `src` to `dst`; 0 if done, 1 if a page
    /// faulted, 2 if it met a guard page (part of `dst` may be written).
    fn leonida_read_in_place(dst: *mut u8, src: *const u8, len: usize) -> u32;
    /// The same by AVX2 for every length (`LEONIDA_GUEST_READ_FAST`): heads
    /// to a 32 byte boundary of the destination by 1, 2, 4, 8 and 16 bytes,
    /// 4 x 32 bytes a turn, then the tail. Callers check for AVX2 first.
    fn leonida_read_in_place_fast(dst: *mut u8, src: *const u8, len: usize) -> u32;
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
    /// How many bytes, by turns of 128, are alike from the start of `a` and
    /// `b` on, of `len`; `usize::MAX` if a page faulted. Needs AVX2; `len`
    /// is a multiple of 128.
    fn leonida_same_wide(a: *const u8, b: *const u8, len: usize) -> usize;
    /// Its instructions that touch memory, `[at, end)`, and where a fault
    /// in them goes on.
    static leonida_same_wide_at: u8;
    static leonida_same_wide_end: u8;
    static leonida_same_wide_fault: u8;
    /// Where it goes on from a guard page.
    static leonida_read_in_place_guard: u8;
    /// The fast routine's copy instructions `[at, end)`, and where a fault
    /// in them goes on.
    static leonida_read_in_place_fast_at: u8;
    static leonida_read_in_place_fast_end: u8;
    static leonida_read_in_place_fast_fault: u8;
    /// Where it goes on from a guard page.
    static leonida_read_in_place_fast_guard: u8;
}

/// How the reads in place go (`LEONIDA_GUEST_READ_FAST`, read once).
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
enum CopyBy {
    /// `rep movsb`, as before the switch.
    Rep,
    /// The switch is on and the CPU has no AVX2: `rep movsb`, counted.
    Plain,
    /// The AVX2 routine.
    Fast,
}

#[cfg(target_arch = "x86_64")]
fn copy_mode() -> CopyBy {
    static MODE: std::sync::OnceLock<CopyBy> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        if !crate::perf_flags::guest_read_fast() {
            CopyBy::Rep
        } else if std::arch::is_x86_feature_detected!("avx2") {
            CopyBy::Fast
        } else {
            CopyBy::Plain
        }
    })
}

/// Copies `len` bytes from `src` to `dst` by the routine the switch picks;
/// 0 if done, 1 if a page faulted, 2 if it met a guard page, as
/// [`leonida_read_in_place`].
///
/// # Safety
/// As [`leonida_read_in_place`]: `dst` is writable for `len` bytes, the
/// ranges do not overlap, and the vectored handler is installed.
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn read_in_place(dst: *mut u8, src: *const u8, len: usize) -> u32 {
    match copy_mode() {
        CopyBy::Rep => unsafe { leonida_read_in_place(dst, src, len) },
        CopyBy::Plain => {
            let failed = unsafe { leonida_read_in_place(dst, src, len) };
            counts::read(counts::Way::Plain, len, failed != 0);
            failed
        }
        CopyBy::Fast => {
            let failed = unsafe { leonida_read_in_place_fast(dst, src, len) };
            counts::read(counts::Way::Fast, len, failed != 0);
            failed
        }
    }
}

/// What the reads in place did with the switch on, for one INFO line a
/// minute.
#[cfg(target_arch = "x86_64")]
mod counts {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    #[derive(Clone, Copy)]
    pub(super) enum Way {
        Fast,
        Plain,
    }

    #[derive(Clone, Copy)]
    enum Stat {
        Fast,
        Plain,
        /// Of the fast ones: under 64 bytes, and from 64 to 255.
        Under64,
        Under256,
        Bytes,
        Faulted,
    }

    const STATS: usize = Stat::Faulted as usize + 1;
    const STRIPES: usize = 16;
    /// How many reads of one stripe between two looks at the clock.
    const LOOK_EVERY: u64 = 1024;
    const REPORT_EVERY_MS: u64 = 60_000;

    /// One stripe of counters on lines of its own, so threads that read do
    /// not write the lines of each other.
    #[repr(align(64))]
    struct Stripe([AtomicU64; STATS]);

    static COUNTS: [Stripe; STRIPES] = [const { Stripe([const { AtomicU64::new(0) }; STATS]) }; STRIPES];

    /// Counts one read of `len` bytes, in the stripe the calling thread's
    /// stack falls in (no thread-local, which would need a destructor), and
    /// says the minute's line when it is due.
    pub(super) fn read(way: Way, len: usize, faulted: bool) {
        let marker = 0u8;
        let page = (std::ptr::addr_of!(marker) as usize) >> 12;
        let at = page.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (usize::BITS - 4);
        let stripe = &COUNTS[at % STRIPES].0;
        let add = |stat: Stat, n: u64| stripe[stat as usize].fetch_add(n, Relaxed) + n;
        let reads = match way {
            Way::Fast => {
                if len < 64 {
                    add(Stat::Under64, 1);
                } else if len < 256 {
                    add(Stat::Under256, 1);
                }
                add(Stat::Fast, 1)
            }
            Way::Plain => add(Stat::Plain, 1),
        };
        add(Stat::Bytes, len as u64);
        if faulted {
            add(Stat::Faulted, 1);
        }
        if reads % LOOK_EVERY == 0 {
            report_if_due();
        }
    }

    fn report_if_due() {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        static LAST_MS: AtomicU64 = AtomicU64::new(0);
        let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
        let last = LAST_MS.load(Relaxed);
        if now.saturating_sub(last) < REPORT_EVERY_MS
            || LAST_MS.compare_exchange(last, now, Relaxed, Relaxed).is_err()
        {
            return;
        }
        let mut total = [0u64; STATS];
        for stripe in &COUNTS {
            for (sum, one) in total.iter_mut().zip(&stripe.0) {
                *sum += one.swap(0, Relaxed);
            }
        }
        let of = |stat: Stat| total[stat as usize];
        tracing::info!(
            "perf: title memory read in place, last {} s: {} by the AVX2 copy ({} under 64 bytes, {} from 64 to 255), \
             {} by the plain copy (no AVX2), {:.1} MiB, {} faulted (LEONIDA_GUEST_READ_FAST)",
            (now - last) / 1000,
            of(Stat::Fast),
            of(Stat::Under64),
            of(Stat::Under256),
            of(Stat::Plain),
            of(Stat::Bytes) as f64 / (1 << 20) as f64,
            of(Stat::Faulted),
        );
    }
}

#[cfg(target_arch = "x86_64")]
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    /// `STATUS_GUARD_PAGE_VIOLATION`.
    const STATUS_GUARD_PAGE_VIOLATION: NTSTATUS = 0x8000_0001_u32 as NTSTATUS;
    /// Puts `PAGE_GUARD` back on the page holding `at` (as `leonida_hle`'s
    /// `memcheck` does).
    ///
    /// # Safety
    ///
    /// Callable from the handler: two kernel calls, no allocation, no lock.
    unsafe fn rearm_guard(at: usize) {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, VirtualProtect, VirtualQuery,
        };
        // SAFETY: plain data, filled by the call.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space into a value of ours.
        let got = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || info.State != MEM_COMMIT || info.Protect & PAGE_GUARD != 0 {
            return;
        }
        let mut old = 0u32;
        // SAFETY: one page of our own address space; only the guard bit is added.
        unsafe { VirtualProtect(at as *const _, 1, info.Protect | PAGE_GUARD, &mut old) };
    }
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched and the
        // faulting thread's context.
        unsafe {
            let r = &*(*info).ExceptionRecord;
            let code = r.ExceptionCode;
            let guard = code == STATUS_GUARD_PAGE_VIOLATION;
            if !guard && code != EXCEPTION_ACCESS_VIOLATION as NTSTATUS && code != EXCEPTION_IN_PAGE_ERROR as NTSTATUS {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            let context = &mut *(*info).ContextRecord;
            let rip = context.Rip as usize;
            // The wide copy: any of its instructions that touch memory.
            if rip >= std::ptr::addr_of!(leonida_copy_wide_at) as usize && rip < std::ptr::addr_of!(leonida_copy_wide_end) as usize {
                if guard && r.NumberParameters >= 2 {
                    rearm_guard(r.ExceptionInformation[1]);
                }
                context.Rip = std::ptr::addr_of!(leonida_copy_wide_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            // The wide comparison, likewise.
            if rip >= std::ptr::addr_of!(leonida_same_wide_at) as usize && rip < std::ptr::addr_of!(leonida_same_wide_end) as usize {
                if guard && r.NumberParameters >= 2 {
                    rearm_guard(r.ExceptionInformation[1]);
                }
                context.Rip = std::ptr::addr_of!(leonida_same_wide_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            let fast_at = std::ptr::addr_of!(leonida_read_in_place_fast_at) as usize;
            let fast_end = std::ptr::addr_of!(leonida_read_in_place_fast_end) as usize;
            if rip >= fast_at && rip < fast_end {
                // As below, for a copy instruction of the fast routine: a guard page
                // has its guard put back and a return of its own.
                if guard && r.NumberParameters >= 2 {
                    rearm_guard(r.ExceptionInformation[1]);
                }
                context.Rip = if guard {
                    std::ptr::addr_of!(leonida_read_in_place_fast_guard) as u64
                } else {
                    std::ptr::addr_of!(leonida_read_in_place_fast_fault) as u64
                };
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            // Only a fault on our own copy instruction is ours; a guard page
            // met anywhere else goes on to its owner.
            if rip != std::ptr::addr_of!(leonida_read_in_place_at) as usize {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            if guard {
                // A guard page (another thread's stack): the kernel took the
                // guard off the page as it raised this, so put it back (its
                // owner's stack still grows through it), and fail the copy
                // at once: the kernel's read fails there too (it leaves the
                // guard on), so asking it would only cost a call.
                if r.NumberParameters >= 2 {
                    rearm_guard(r.ExceptionInformation[1]);
                }
                context.Rip = std::ptr::addr_of!(leonida_read_in_place_guard) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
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
    copy_in_place(src, dst, len) == InPlace::Done
}

/// The most bytes from its start [`prefetch`] asks for of a range (and its
/// last line): a table constant view's fill is mostly a few hundred bytes,
/// and the processor's own stream prefetch follows a longer one.
const PREFETCH_HEAD: usize = 512;

/// The addresses of the cache lines [`prefetch`] asks for of `[src, src +
/// len)`: an address every 64 bytes of its first [`PREFETCH_HEAD`] bytes,
/// its last byte where that is in a line not asked yet, and the first byte
/// of the next 4 KiB page where the range runs into it past those bytes
/// (the processor's stream prefetch stops at a page's end). Every address
/// lies in the range; at most 10.
fn prefetch_lines(src: usize, len: usize) -> impl Iterator<Item = usize> {
    let head = len.min(PREFETCH_HEAD);
    let lines = (0..head).step_by(64).map(move |o| src.wrapping_add(o));
    // (the line of the range's last byte, unless the head's last address is in it)
    let end = src.wrapping_add(len.saturating_sub(1));
    let head_end = src.wrapping_add(head.saturating_sub(1) / 64 * 64);
    let last = (len != 0 && end / 64 != head_end / 64).then_some(end);
    let to_page = 4096 - (src & 4095);
    let page = (to_page < len && to_page >= head).then(|| src.wrapping_add(to_page));
    lines.chain(last).chain(page)
}

/// Asks the processor to bring the start of `[src, src + len)` into its
/// first-level cache (`prefetcht0`), for a copy of it some copies later.
/// A hint only: it never faults, whatever the address (not mapped, a guard
/// page, no access), and never consumes a guard page's one-shot fault; it
/// writes nothing, and a copy that comes before the lines arrive only goes
/// at its usual speed.
pub(crate) fn prefetch(src: *const u8, len: usize) {
    #[cfg(target_arch = "x86_64")]
    for line in prefetch_lines(src as usize, len) {
        // SAFETY: `prefetcht0` is a hint that reads no byte the program
        // sees and never faults on any address.
        unsafe {
            std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(line as *const i8);
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (src, len);
}

/// How a copy in place with nothing asked first went ([`copy_in_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InPlace {
    /// Every byte copied.
    Done,
    /// A page faulted (not mapped, not readable, an in-page error), or there
    /// is no copy in place on this architecture: the kernel may read the
    /// range.
    Faulted,
    /// The copy met a guard page, whose guard is put back: the range is no
    /// title memory (a thread's stack), and the kernel is not to touch it.
    Guard,
}

/// [`copy_known`], saying how it went. Part of `dst` may be written unless
/// [`InPlace::Done`].
pub(crate) fn copy_in_place(src: *const u8, dst: *mut u8, len: usize) -> InPlace {
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // SAFETY: `dst` is the caller's mapped writable memory of `len`
        // bytes; a fault reading the source goes to the failure return, a
        // guard page to its own.
        match unsafe { read_in_place(dst, src, len) } {
            0 => InPlace::Done,
            2 => InPlace::Guard,
            _ => InPlace::Faulted,
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        InPlace::Faulted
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

/// The bytes one turn of [`same_known`] compares.
pub(crate) const SAME_TURN: usize = 128;

/// How many bytes from its start title memory at `src` holds as `ours`
/// does, by whole turns of [`SAME_TURN`] (what is left of a turn at the end
/// is not looked at): the turn behind them differs, or is not whole. `Some(0)`
/// too where the processor has no AVX2: the caller compares by itself then.
/// `None` if a page faulted. Nothing is copied: a caller that acts on the
/// bytes takes them again.
pub(crate) fn same_known(src: *const u8, ours: &[u8]) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        install();
        let len = ours.len() / SAME_TURN * SAME_TURN;
        // SAFETY: AVX2 is there; it only loads, `ours` for `len` bytes and
        // title memory, where a fault goes to its failure return.
        let same = unsafe { leonida_same_wide(src, ours.as_ptr(), len) };
        return (same != usize::MAX).then_some(same);
    }
    let _ = (src, ours);
    Some(0)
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
                || unsafe { read_in_place(dst, src, len) } == 0,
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
            || unsafe { read_in_place(dst, src, len) } == 0,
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

    /// `pages` readable and writable pages followed by one no-access page.
    struct Fenced {
        base: *mut u8,
        pages: usize,
    }

    impl Fenced {
        fn new(pages: usize) -> Self {
            use windows_sys::Win32::System::Memory::{
                MEM_COMMIT, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
            };
            let all = (pages + 1) * PAGE;
            let base = unsafe { VirtualAlloc(std::ptr::null(), all, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as *mut u8;
            assert!(!base.is_null());
            let mut old = 0;
            assert!(unsafe { VirtualProtect(base.add(pages * PAGE).cast(), PAGE, PAGE_NOACCESS, &mut old) } != 0);
            Self { base, pages }
        }

        /// The address `len` bytes before the fence.
        fn ending(&self, len: usize) -> *mut u8 {
            unsafe { self.base.add(self.pages * PAGE - len) }
        }

        fn open(&mut self) -> &mut [u8] {
            unsafe { std::slice::from_raw_parts_mut(self.base, self.pages * PAGE) }
        }
    }

    impl Drop for Fenced {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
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
                let failed =
                    unsafe { leonida_read_in_place_fast(got.as_mut_ptr().add(dst_at), source.as_ptr().add(src_at), len) };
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
            assert_eq!(unsafe { leonida_read_in_place_fast(ours.as_mut_ptr().add(3), src, len) }, 0, "len {len}");
            assert!(ours[3..3 + len] == bytes[2 * PAGE - len..], "len {len}");
            assert!(ours[..3].iter().chain(&ours[3 + len..]).all(|&b| b == 0xEE), "len {len}");
            to.open().fill(0xEE);
            let dst = to.ending(len);
            assert_eq!(unsafe { leonida_read_in_place_fast(dst, bytes.as_ptr().add(1), len) }, 0, "len {len}");
            let written = to.open();
            assert!(written[2 * PAGE - len..] == bytes[1..1 + len], "len {len}");
            assert!(written[..2 * PAGE - len].iter().all(|&b| b == 0xEE), "len {len}");
            for over in [1, 9, 40] {
                let read_over = unsafe { leonida_read_in_place_fast(ours.as_mut_ptr(), from.ending(len).add(over), len) };
                assert_eq!(read_over, 1, "a read {over} past the source, len {len}");
                let write_over = unsafe { leonida_read_in_place_fast(to.ending(len).add(over), bytes.as_ptr(), len) };
                assert_eq!(write_over, 1, "a write {over} past the destination, len {len}");
            }
        }
    }

    /// The reads of the plain routine and the fast one agree on every
    /// length, and on a page that is not there (1, both).
    #[test]
    fn the_plain_and_the_fast_copy_agree_on_bytes_and_on_a_fault() {
        if !has_avx2() {
            return;
        }
        install();
        let mut from = Fenced::new(1);
        let bytes = pattern(PAGE);
        from.open().copy_from_slice(&bytes);
        for len in [0, 1, 7, 8, 31, 32, 33, 63, 64, 127, 128, 129, 255, 256, 257, 1000, PAGE] {
            let (mut plain, mut fast) = (vec![0u8; PAGE + 8], vec![0u8; PAGE + 8]);
            let (a, b) = unsafe {
                (
                    leonida_read_in_place(plain.as_mut_ptr(), from.ending(len), len),
                    leonida_read_in_place_fast(fast.as_mut_ptr(), from.ending(len), len),
                )
            };
            assert_eq!((a, b), (0, 0), "len {len}");
            assert!(plain == fast, "len {len}");
            if len != 0 {
                let (a, b) = unsafe {
                    (
                        leonida_read_in_place(plain.as_mut_ptr(), from.ending(len).add(1), len),
                        leonida_read_in_place_fast(fast.as_mut_ptr(), from.ending(len).add(1), len),
                    )
                };
                assert_eq!((a, b), (1, 1), "a read one byte past the source, len {len}");
            }
        }
    }

    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, PAGE_READWRITE,
        VirtualAlloc, VirtualFree, VirtualProtect, VirtualQuery,
    };

    const GUARD_CHILD: &str = "LEONIDA_SAFECOPY_GUARD_CHILD";
    const CHILD_TEST: &str = "safecopy::tests::a_guard_page_fails_the_copy_and_keeps_the_guard";

    fn protection_of(at: usize) -> u32 {
        // SAFETY: plain data, filled by the call.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space.
        let got = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        assert_ne!(got, 0);
        info.Protect
    }

    /// Two pages of 7s, the second then given `second`.
    fn two_pages(second: u32) -> usize {
        // SAFETY: a fresh allocation of ours.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x2000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: our own two committed pages.
        unsafe { (base as *mut u8).write_bytes(7, 0x2000) };
        let mut old = 0u32;
        // SAFETY: our own page.
        assert_ne!(unsafe { VirtualProtect((base + 0x1000) as *const _, 0x1000, second, &mut old) }, 0);
        base
    }

    fn free(base: usize) {
        // SAFETY: our own allocation.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// What the child does: copies into a guard page fail as such and leave
    /// the guard on; the ray tracing read in place (on in the child) fails
    /// there without taking the guard off; a page with no access is a fault.
    fn guard_probe() {
        let mut buf = [0u8; 16];
        let base = two_pages(PAGE_READWRITE | PAGE_GUARD);
        let guard = base + 0x1000;
        assert_eq!(copy_in_place(base as *const u8, buf.as_mut_ptr(), 16), InPlace::Done);
        assert_eq!(buf, [7; 16]);
        assert_eq!(copy_in_place((guard - 8) as *const u8, buf.as_mut_ptr(), 16), InPlace::Guard, "into the guard page");
        assert_ne!(protection_of(guard) & PAGE_GUARD, 0, "the guard is put back");
        assert_eq!(copy_in_place(guard as *const u8, buf.as_mut_ptr(), 4), InPlace::Guard, "again: the guard holds");
        assert_ne!(protection_of(guard) & PAGE_GUARD, 0);
        assert!(!copy_known(guard as *const u8, buf.as_mut_ptr(), 4));
        assert_ne!(protection_of(guard) & PAGE_GUARD, 0);
        assert!(crate::perf_flags::rt_fast_read(), "the child runs with LEONIDA_RT_FAST_READ=1");
        assert!(!crate::rt::read_bytes(guard as u64, &mut buf[..4]), "the ray tracing read fails there");
        assert_ne!(protection_of(guard) & PAGE_GUARD, 0, "the ray tracing read leaves the guard on");
        let mut whole = [0u8; 8];
        assert!(crate::rt::read_bytes((base + 0x100) as u64, &mut whole), "a readable page is read");
        assert_eq!(whole, [7; 8]);
        free(base);
        let base = two_pages(PAGE_NOACCESS);
        assert_eq!(copy_in_place((base + 0x1000) as *const u8, buf.as_mut_ptr(), 4), InPlace::Faulted);
        free(base);
    }

    /// Runs in a child process: a guard page met by the copy without the
    /// handler's case kills the process (`0x80000001`), which a test cannot
    /// survive.
    #[test]
    fn a_guard_page_fails_the_copy_and_keeps_the_guard() {
        if std::env::var_os(GUARD_CHILD).is_some() {
            guard_probe();
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", CHILD_TEST, "--test-threads=1", "--nocapture"])
            .env(GUARD_CHILD, "1")
            .env("LEONIDA_RT_FAST_READ", "1")
            .output()
            .expect("child process");
        assert!(
            out.status.success(),
            "the probe died or failed: {:?}\n{}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        // A renamed test makes the child run nothing and exit 0: demand proof it ran.
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("1 passed"), "the child ran no test:\n{stdout}");
    }
}

/// The tests of the wide copy into card memory ([`copy_known_wide`]).
#[cfg(all(test, target_arch = "x86_64"))]
mod wide_tests {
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

    /// The wide comparison against the plain one: each place of the first
    /// byte that differs, starts on and off a line, and lengths not of whole
    /// turns; a fault before the difference and one behind it.
    #[test]
    fn the_wide_comparison_stops_at_the_turn_that_differs() {
        if !has_avx2() {
            return;
        }
        let bytes = pattern(1200);
        for (from, off) in [(0, 0), (1, 0), (0, 3), (17, 40)] {
            for len in [0, 1, 127, 128, 129, 255, 256, 511, 640, 1000] {
                let mut theirs = vec![0u8; 1200];
                theirs[off..off + len].copy_from_slice(&bytes[from..from + len]);
                let ours = &bytes[from..from + len];
                let same = |theirs: &[u8]| same_known(theirs[off..].as_ptr(), ours);
                let whole = len / SAME_TURN * SAME_TURN;
                assert_eq!(same(&theirs), Some(whole), "alike, len {len}");
                for at in 0..len {
                    theirs[off + at] ^= 1 << (at % 8);
                    assert_eq!(same(&theirs), Some((at / SAME_TURN * SAME_TURN).min(whole)), "at {at} of {len}");
                    theirs[off + at] ^= 1 << (at % 8);
                }
            }
        }
        let mut fenced = Fenced::new(1);
        fenced.open()[PAGE - 256..].copy_from_slice(&bytes[..256]);
        let src = fenced.ending(256).cast_const();
        assert_eq!(same_known(src, &bytes[..256]), Some(256), "up to the fence");
        assert_eq!(same_known(src, &bytes[..383]), Some(256), "not a whole turn over it");
        assert_eq!(same_known(src, &bytes[..384]), None, "over it");
        fenced.open()[PAGE - 100] ^= 1;
        assert_eq!(same_known(src, &bytes[..384]), Some(128), "the difference comes first");
    }

    /// A guard page met by the comparison: the answer is `None`, and the
    /// guard is back on it.
    #[test]
    fn the_wide_comparison_puts_a_guard_back() {
        use windows_sys::Win32::System::Memory::{PAGE_GUARD, PAGE_READWRITE, VirtualProtect};
        if !has_avx2() {
            return;
        }
        let fenced = Fenced::new(2);
        let mut old = 0;
        // SAFETY: the second page of ours.
        assert_ne!(unsafe { VirtualProtect(fenced.base.add(PAGE).cast(), PAGE, PAGE_READWRITE | PAGE_GUARD, &mut old) }, 0);
        let ours = vec![0u8; 2 * PAGE];
        for turn in 0..2 {
            assert_eq!(same_known(fenced.base, &ours), None, "met again, turn {turn}");
        }
        assert_eq!(same_known(fenced.base, &ours[..PAGE]), Some(PAGE));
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

#[cfg(test)]
mod prefetch_tests {
    use super::{PREFETCH_HEAD, prefetch, prefetch_lines};

    fn lines(src: usize, len: usize) -> Vec<usize> {
        prefetch_lines(src, len).collect()
    }

    #[test]
    fn every_line_asked_lies_in_the_range_and_its_ends_are_asked() {
        for src in [0x1000usize, 0x1010, 0x1fc0, 0x1ff8, 0x2_0000 - 100] {
            for len in [1usize, 8, 63, 64, 65, 200, 256, 511, 512, 513, 4096, 70_000] {
                let asked = lines(src, len);
                assert!(!asked.is_empty());
                assert!(asked.len() <= 10, "{src:#x}+{len}: {} lines", asked.len());
                assert!(asked.iter().all(|&a| a >= src && a < src + len), "{src:#x}+{len}: {asked:x?}");
                assert_eq!(asked[0], src, "the first byte");
                assert!(asked.iter().any(|&a| a / 64 == (src + len - 1) / 64), "{src:#x}+{len}: the last line");
            }
        }
        assert!(lines(0x1000, 0).is_empty(), "nothing asked of an empty range");
    }

    #[test]
    fn a_range_running_into_the_next_page_asks_its_first_line() {
        // 0x1f00 + 1000 crosses 0x2000 past the head's bytes.
        let asked = lines(0x1e00, 1000);
        assert!(0x2000 - 0x1e00 >= PREFETCH_HEAD);
        assert!(asked.contains(&0x2000), "{asked:x?}");
        // Within the head already: not asked twice.
        let asked = lines(0x1f80, 600);
        assert_eq!(asked.iter().filter(|&&a| a == 0x2000).count(), 1, "{asked:x?}");
        // A range inside one page asks no other.
        assert!(lines(0x1000, 2000).iter().all(|&a| a < 0x2000));
    }

    #[test]
    fn asking_never_faults_whatever_the_address() {
        prefetch(std::ptr::null(), 4096);
        prefetch(64 as *const u8, 1);
        prefetch(0x7ff0_0000_0000 as *const u8, 100_000);
        let bytes = vec![5u8; 300];
        prefetch(bytes.as_ptr(), bytes.len());
        assert_eq!(bytes, vec![5u8; 300], "nothing written");
    }
}
