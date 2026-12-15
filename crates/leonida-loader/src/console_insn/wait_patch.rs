//! `monitorx` and `mwaitx` rewritten in place where they first fault, so the
//! title's wait loops no longer raise an exception at every turn.
//!
//! The title waits in spin loops built on AMD's `monitorx` and `mwaitx`. A
//! processor without them (every Intel one) raises an illegal-instruction
//! exception at each, which [`super::emulate`] serves: `monitorx` does
//! nothing, `mwaitx` is one `pause`, no register changes. That is tens of
//! thousands of exceptions a second in play, each a round trip through the
//! kernel.
//!
//! The rewrite gives the same: `monitorx` becomes a NOP of its length (a
//! `nop` with a memory operand reads no memory), `mwaitx` becomes `pause`
//! then a one-byte `nop`. No register and no flag changes, as emulated.
//! `mwaitx` may return at once for no reason, so code that runs it checks
//! its condition again in a loop: a `pause` keeps that loop's meaning, as
//! the emulation already did; each turn is only shorter, without the
//! exception's round trip.
//!
//! The patch is [`super::insertq_thunk`]'s mechanism, without a thunk: at
//! the fault, once per site, only in a mapped image's code, the bytes
//! changed in one compare-exchange of the aligned 8 or 16 bytes that hold
//! them, the site remembered before they change, one thread replacing at a
//! time. A thread that faulted on the old bytes and reads the new ones
//! resumes at the same address and runs them ([`resumes`]). The sites are
//! remembered in a table of their own ([`SITES`] of them), apart from the
//! `insertq` and zeroing loop ones. Only the plain encodings and their
//! address-size forms are rewritten; any other, a site across a 16-byte
//! boundary, or anything that fails, stays emulated, as before.
//! `LEONIDA_MWAITX_PATCH=0` emulates every execution instead.

/// The switch that turns the rewrite off.
const SWITCH: &str = "LEONIDA_MWAITX_PATCH";

/// `monitorx` (RAX's address), and with an address-size prefix (EAX's).
const MONITORX: [u8; 3] = [0x0F, 0x01, 0xFA];
const MONITORX_ADDR32: [u8; 4] = [0x67, 0x0F, 0x01, 0xFA];
/// `mwaitx`, and with an address-size prefix, which changes nothing.
const MWAITX: [u8; 3] = [0x0F, 0x01, 0xFB];
const MWAITX_ADDR32: [u8; 4] = [0x67, 0x0F, 0x01, 0xFB];
/// `nop dword [rax]`, `nop dword [rax + 0]`: no memory is read.
const NOP3: [u8; 3] = [0x0F, 0x1F, 0x00];
const NOP4: [u8; 4] = [0x0F, 0x1F, 0x40, 0x00];
/// `pause`, then `nop` or its 2-byte form `xchg ax, ax`.
const PAUSE_NOP: [u8; 3] = [0xF3, 0x90, 0x90];
const PAUSE_NOP2: [u8; 4] = [0xF3, 0x90, 0x66, 0x90];

/// The encodings rewritten, with what each becomes (as long).
const REWRITES: [(&[u8], &[u8]); 4] = [
    (&MONITORX, &NOP3),
    (&MONITORX_ADDR32, &NOP4),
    (&MWAITX, &PAUSE_NOP),
    (&MWAITX_ADDR32, &PAUSE_NOP2),
];

/// The wait sites remembered; past this, new ones stay emulated.
const SITES: usize = 512;

/// What the instruction of bytes `site` (exactly its bytes) becomes; None
/// for an encoding not rewritten (it stays emulated).
fn replacement(site: &[u8]) -> Option<&'static [u8]> {
    REWRITES
        .iter()
        .find(|(old, _)| *old == site)
        .map(|(_, new)| *new)
}

#[cfg(windows)]
pub(super) use host::{configure, counts, emulated, patch, resumes};

#[cfg(windows)]
mod host {
    use super::super::insertq_thunk;
    use super::{SITES, SWITCH, replacement};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

    /// Whether sites are rewritten (read once, before the title runs).
    static ON: AtomicBool = AtomicBool::new(false);
    /// The sites tried, as [`insertq_thunk`]'s table holds its own: the
    /// address shifted left by one, the low bit set when rewritten; 0 free.
    static TRIED: [AtomicU64; SITES] = [const { AtomicU64::new(0) }; SITES];
    /// `TRIED` was found full (said once in the log).
    static FULL: AtomicBool = AtomicBool::new(false);
    /// Executions emulated: `monitorx`, `mwaitx` (diagnostics).
    static EMULATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    /// Sites rewritten, and left to emulation (diagnostics).
    static REWRITTEN: AtomicU64 = AtomicU64::new(0);
    static REFUSED: AtomicU64 = AtomicU64::new(0);

    /// Reads [`SWITCH`] once: on unless it says off.
    pub(in super::super) fn configure() {
        let on = std::env::var_os(SWITCH).is_none() || leonida_core::switch::on(SWITCH);
        ON.store(on, Relaxed);
    }

    /// Turns the rewrite on whatever the environment says (tests).
    #[cfg(test)]
    pub(in super::super) fn force_on() {
        ON.store(true, Relaxed);
    }

    /// Counts one emulated execution of `mwaitx` (true) or `monitorx`.
    pub(in super::super) fn emulated(mwaitx: bool) {
        if let Some(count) = EMULATED.get(usize::from(mwaitx)) {
            count.fetch_add(1, Relaxed);
        }
    }

    /// Whether the undecodable instruction at `at` is a site rewritten here:
    /// a thread that faulted on the old bytes and read the new ones runs
    /// them by resuming there.
    pub(in super::super) fn resumes(at: u64) -> bool {
        insertq_thunk::tried_in(&TRIED, at) == Some(true)
    }

    /// Whether the site at `at` was tried, and rewritten (tests).
    #[cfg(test)]
    pub(in super::super) fn tried(at: u64) -> Option<bool> {
        insertq_thunk::tried_in(&TRIED, at)
    }

    /// `monitorx` and `mwaitx` executions emulated, sites rewritten, sites
    /// left to emulation.
    pub(in super::super) fn counts() -> [u64; 4] {
        [
            EMULATED[0].load(Relaxed),
            EMULATED[1].load(Relaxed),
            REWRITTEN.load(Relaxed),
            REFUSED.load(Relaxed),
        ]
    }

    /// Rewrites the `monitorx` or `mwaitx` at `at`, ending at `next`, in
    /// place ([`replacement`]). Tried once per site.
    ///
    /// # Safety
    /// `at` is the address of an instruction the processor ran, `next` the
    /// address after it.
    pub(in super::super) unsafe fn patch(at: u64, next: u64, mwaitx: bool) {
        if !ON.load(Relaxed)
            || insertq_thunk::tried_in(&TRIED, at).is_some()
            || !insertq_thunk::has_room_in(&TRIED, &FULL, "monitorx and mwaitx")
            || super::super::REPLACING.load(Relaxed)
        {
            return;
        }
        let n = next.wrapping_sub(at) as usize;
        if n > 15 {
            return;
        }
        let mut site = [0u8; 15];
        // SAFETY: the instruction's bytes, which the processor fetched.
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, site.as_mut_ptr(), n) };
        let old = &site[..n];
        let what = if mwaitx { "mwaitx" } else { "monitorx" };
        // SAFETY: forwarded from the caller.
        let done =
            unsafe { insertq_thunk::rewrite_site(what, &TRIED, &FULL, at, old, replacement(old)) };
        let count = match done {
            Some(true) => &REWRITTEN,
            Some(false) => &REFUSED,
            None => return,
        };
        let total = count.fetch_add(1, Relaxed) + 1;
        if total.is_power_of_two() {
            let [monitorx, mwaitx, rewritten, refused] = counts();
            tracing::info!(
                monitorx_emulated = monitorx,
                mwaitx_emulated = mwaitx,
                sites_rewritten = rewritten,
                sites_left_to_emulation = refused,
                "console instructions: monitorx/mwaitx rewritten in place"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Op, classify};
    use super::{
        MONITORX, MONITORX_ADDR32, MWAITX, MWAITX_ADDR32, NOP3, NOP4, PAUSE_NOP, PAUSE_NOP2,
        REWRITES, replacement,
    };

    #[test]
    fn each_encoding_becomes_a_nop_or_a_pause_of_its_length() {
        assert_eq!(replacement(&MONITORX), Some(&NOP3[..]));
        assert_eq!(replacement(&MONITORX_ADDR32), Some(&NOP4[..]));
        assert_eq!(replacement(&MWAITX), Some(&PAUSE_NOP[..]));
        assert_eq!(replacement(&MWAITX_ADDR32), Some(&PAUSE_NOP2[..]));
        assert_eq!(PAUSE_NOP2, [0xF3, 0x90, 0x66, 0x90]);
        for (old, new) in REWRITES {
            assert_eq!(old.len(), new.len());
        }
    }

    #[test]
    fn other_bytes_are_left_to_emulation() {
        // A REX prefix, segment prefixes, a doubled address-size prefix, a
        // cut site, a longer one, another instruction, nothing.
        for site in [
            &[0x48, 0x0F, 0x01, 0xFA][..],
            &[0x2E, 0x0F, 0x01, 0xFB],
            &[0x64, 0x0F, 0x01, 0xFA],
            &[0x67, 0x67, 0x0F, 0x01, 0xFB],
            &[0x0F, 0x01],
            &[0x0F, 0x01, 0xFB, 0x90],
            &[0x0F, 0x01, 0xFC],
            &[],
        ] {
            assert_eq!(replacement(site), None, "{site:02x?}");
        }
    }

    /// What the emulator decodes is what is rewritten, and what is written
    /// is nothing the emulator serves: a thread that reads it resumes.
    #[test]
    fn the_rewritten_bytes_are_what_the_processor_runs() {
        let at = 0x1_4000_1000;
        assert_eq!(classify(&MONITORX, at).op, Some(Op::Monitorx));
        assert_eq!(classify(&MONITORX_ADDR32, at).op, Some(Op::Monitorx));
        assert_eq!(classify(&MWAITX, at).op, Some(Op::Mwaitx));
        assert_eq!(classify(&MWAITX_ADDR32, at).op, Some(Op::Mwaitx));
        for (old, new) in REWRITES {
            assert_eq!(classify(old, at).next, at + old.len() as u64);
            let mut decoder =
                iced_x86::Decoder::with_ip(64, new, at, iced_x86::DecoderOptions::NONE);
            let first = decoder.decode();
            assert_eq!(classify(new, at).op, None, "{new:02x?}");
            match first.code() {
                iced_x86::Code::Nop_rm32 => {
                    assert_eq!(first.len(), new.len());
                }
                iced_x86::Code::Pause => {
                    let second = decoder.decode().code();
                    assert!(
                        matches!(second, iced_x86::Code::Nopd | iced_x86::Code::Nopw),
                        "{new:02x?}: {second:?}"
                    );
                    assert_eq!(decoder.position(), new.len());
                }
                other => panic!("{new:02x?} decodes as {other:?}"),
            }
        }
    }

    /// The test site's bytes: `monitorx; mwaitx; 67 mwaitx; ret`; the last
    /// wait crosses 8 bytes, so it takes the 16-byte compare-exchange.
    const SITE: [u8; 11] = [
        0x0F, 0x01, 0xFA, 0x0F, 0x01, 0xFB, 0x67, 0x0F, 0x01, 0xFB, 0xC3,
    ];
    /// The waits in [`SITE`]: their offsets.
    const WAITS: [u64; 3] = [0, 3, 6];

    // The site of the test below, at the start of an aligned 16 bytes of
    // this image's code.
    #[cfg(all(windows, target_arch = "x86_64"))]
    std::arch::global_asm!(
        ".text",
        ".p2align 4",
        ".globl leonida_wait_patch_test_site",
        "leonida_wait_patch_test_site:",
        ".byte 0x0f, 0x01, 0xfa",
        ".byte 0x0f, 0x01, 0xfb",
        ".byte 0x67, 0x0f, 0x01, 0xfb",
        "ret",
    );
    #[cfg(all(windows, target_arch = "x86_64"))]
    unsafe extern "C" {
        fn leonida_wait_patch_test_site();
    }

    /// The whole path, on this host: the waits of [`SITE`] are run through
    /// a vectored handler into [`super::super::emulate`], as in the title.
    /// In this image's code they are rewritten and then raise nothing; in
    /// memory that is not an image's, they stay emulated, the bytes as they
    /// were. Registers and flags are kept at every run. Only on a host
    /// without MONITORX.
    ///
    /// The emulator's globals are shared: the tests that run it hold
    /// `EMULATE_TESTS`, the waits' table is this module's alone, and a turn
    /// that finds another thread replacing (`REPLACING`) only puts the
    /// rewrite off to a later fault, so the checks wait for it.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn sites_are_rewritten_once_in_image_code_and_emulated_elsewhere() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        use windows_sys::Win32::Foundation::EXCEPTION_ILLEGAL_INSTRUCTION;
        use windows_sys::Win32::System::Diagnostics::Debug::{
            AddVectoredExceptionHandler, EXCEPTION_POINTERS, RemoveVectoredExceptionHandler,
        };
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };

        /// The range the handler serves, and the faults it served there.
        static FROM: AtomicU64 = AtomicU64::new(0);
        static TO: AtomicU64 = AtomicU64::new(0);
        static FAULTS: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
            // SAFETY: the system passes the exception being dispatched.
            unsafe {
                let ctx = &mut *(*info).ContextRecord;
                if (*(*info).ExceptionRecord).ExceptionCode != EXCEPTION_ILLEGAL_INSTRUCTION
                    || !(FROM.load(Relaxed)..TO.load(Relaxed)).contains(&ctx.Rip)
                {
                    return 0;
                }
                FAULTS.fetch_add(1, Relaxed);
                super::super::emulate(ctx)
            }
        }

        // CPUID 8000_0001h ECX bit 29: MONITORX and MWAITX; the extended
        // leaf is read only when the processor has it.
        let has_monitorx = {
            use std::arch::x86_64::__cpuid;
            __cpuid(0x8000_0000).eax >= 0x8000_0001 && __cpuid(0x8000_0001).ecx & 1 << 29 != 0
        };
        if has_monitorx {
            eprintln!("wait patch: this host has MONITORX, nothing faults");
            return;
        }
        let _serial = super::super::EMULATE_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        super::host::force_on();

        // Runs `site` with general registers given values and the carry
        // set: the faults it raised, after checking that the registers and
        // the flags came back as they went.
        let run = |site: u64| -> u64 {
            let given: [u64; 6] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
            let [mut rax, mut rcx, mut rdx, mut rsi, mut rdi, mut r8] = given;
            let (flags_in, flags_out): (u64, u64);
            let faults = FAULTS.load(Relaxed);
            // SAFETY: the site is a leaf that ends in `ret`; it changes no
            // register, natively, rewritten or emulated.
            unsafe {
                std::arch::asm!(
                    "stc",
                    "pushfq", "pop {fi}",
                    "call {site}",
                    "pushfq", "pop {fo}",
                    site = in(reg) site,
                    fi = out(reg) flags_in, fo = out(reg) flags_out,
                    inout("rax") rax, inout("rcx") rcx, inout("rdx") rdx,
                    inout("rsi") rsi, inout("rdi") rdi, inout("r8") r8,
                );
            }
            assert_eq!([rax, rcx, rdx, rsi, rdi, r8], given, "registers");
            assert_eq!(flags_out, flags_in, "flags");
            FAULTS.load(Relaxed) - faults
        };
        let bytes = |at: u64| -> [u8; SITE.len()] {
            // SAFETY: the bytes of a site.
            unsafe { std::ptr::read(at as *const [u8; SITE.len()]) }
        };
        let tried = |at: u64| WAITS.map(|w| super::host::tried(at + w));

        // SAFETY: first in the chain, removed below.
        let veh = unsafe { AddVectoredExceptionHandler(1, Some(handler)) };
        assert!(!veh.is_null());

        // In this image's code: rewritten where they fault.
        let site = leonida_wait_patch_test_site as *const () as u64;
        assert_eq!(bytes(site), SITE);
        FROM.store(site, Relaxed);
        TO.store(site + SITE.len() as u64, Relaxed);
        let before = super::counts();
        assert_eq!(run(site), 3, "the first run faults on each wait");
        let mut turns = 1;
        while tried(site) != [Some(true); 3] && turns < 1000 {
            run(site);
            turns += 1;
        }
        assert_eq!(
            tried(site),
            [Some(true); 3],
            "rewritten within {turns} runs"
        );
        assert_eq!(
            bytes(site),
            [
                0x0F, 0x1F, 0x00, 0xF3, 0x90, 0x90, 0xF3, 0x90, 0x66, 0x90, 0xC3
            ]
        );
        for _ in 0..1000 {
            assert_eq!(run(site), 0, "a rewritten site does not fault");
        }
        let after = super::counts();
        assert!(
            after[2] >= before[2] + 3,
            "three sites rewritten: {before:?} {after:?}"
        );

        // In memory that is not an image's: emulated at every run, as before.
        // SAFETY: one RWX test page.
        let page = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        } as *mut u8;
        assert!(!page.is_null());
        // SAFETY: the site fits the page.
        unsafe { std::ptr::copy_nonoverlapping(SITE.as_ptr(), page, SITE.len()) };
        let site = page as u64;
        FROM.store(site, Relaxed);
        TO.store(site + SITE.len() as u64, Relaxed);
        let mut turns = 0;
        while tried(site) != [Some(false); 3] && turns < 1000 {
            assert_eq!(run(site), 3, "each run faults on each wait");
            turns += 1;
        }
        assert_eq!(tried(site), [Some(false); 3], "left to emulation");
        for _ in 0..3 {
            assert_eq!(run(site), 3, "and stays emulated");
        }
        assert_eq!(bytes(site), SITE, "the bytes stay");

        // SAFETY: the handler added above; the test page.
        unsafe {
            RemoveVectoredExceptionHandler(veh);
            VirtualFree(page as _, 0, MEM_RELEASE);
        }
    }
}
