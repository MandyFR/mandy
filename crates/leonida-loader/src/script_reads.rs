//! Reads of the title's scripts through nothing, answered 0 (Series X 1.0.2.1). On unless `LEONIDA_SCRIPT_READS=0`.
//!
//! The title's script interpreter takes values through addresses its scripts hold, without looking whether there is
//! one. A script that starts while a save or a mission loads can hold the address of something that is not there yet, or
//! no longer: the read then ends the title (`+0x3de5030`, `+0x3de527d` and `+0x3de915c` in players' reports).
//!
//! [`PLACES`] are the interpreter's reads whose value goes on the script's stack and nowhere else. Below
//! [`NOTHING_BELOW`], where Windows maps nothing, each gives 0, as if the memory were there and empty; the two that
//! compare a number with a list's length compare it with 0, and the interpreter takes its own way for "no such entry".
//! Nothing of the engine's own goes on with such a 0.
//!
//! [`COPIES`] are the interpreter's copies of a few bytes onto the script's stack (`+0x3de6491` in a player's report): from
//! nothing they leave zeros there, as those reads do. The fault is in the C library's copy then ([`Copy`]).
//!
//! What it writes or calls through nothing stays a crash, and so do its other copies and a place that comes back without
//! the title getting on.
//!
//! [`crate::script_guard`] is asked before: where it knows the script, or what it asks for, its answer is the better one.
//!
//! Nothing is changed unless the title's instruction as it stands is one of the kinds expected ([`Read::at`]). The
//! handler only counts; [`script_reads_notice`] has another thread say it.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md): where the reads are; the rest was written here.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, WriteProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::crash::diagnostic_read;

/// Windows maps nothing in a process's first 64 KiB.
const NOTHING_BELOW: usize = 0x1_0000;

/// The interpreter's reads, in order.
static PLACES: [usize; 49] = [
    0x3de_27ee, 0x3de_2963, 0x3de_298c, 0x3de_29d2, 0x3de_2b48, 0x3de_2b7b, 0x3de_2c30, 0x3de_2dd7, 0x3de_2f54, 0x3de_312e,
    0x3de_3655, 0x3de_39b5, 0x3de_39f1, 0x3de_4412, 0x3de_45c6, 0x3de_45d8, 0x3de_460a, 0x3de_475c, 0x3de_4797, 0x3de_498e,
    0x3de_49a5, 0x3de_4ad5, 0x3de_4ae7, 0x3de_4f10, 0x3de_5030, 0x3de_508d, 0x3de_527d, 0x3de_52cb, 0x3de_531d, 0x3de_53eb,
    0x3de_5401, 0x3de_5553, 0x3de_5770, 0x3de_591f, 0x3de_61cd, 0x3de_62ca, 0x3de_64b2, 0x3de_683b, 0x3de_6899, 0x3de_6d94,
    0x3de_6dc8, 0x3de_792b, 0x3de_8a50, 0x3de_8e27, 0x3de_915c, 0x3de_916c, 0x3de_922e, 0x3de_9530, 0x3de_9724,
];

/// The interpreter's copies onto the script's stack: from where on its call is looked for, and up to where at most it
/// ends. The bytes are at an address the script gives, or at a place behind it; how many, its instruction says.
static COPIES: [(usize, usize); 2] = [(0x3de_6489, 0x3de_6491), (0x3de_78fc, 0x3de_7913)];
/// Where each of them goes on behind its call, 0 where none was found.
static BEHIND: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Where the known image is, 0 without it or switched off.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Answers so far, the places given up, and the place of the last answer.
static ANSWERED: AtomicU64 = AtomicU64::new(0);
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicUsize = AtomicUsize::new(0);

/// One of the interpreter's reads, as its instruction says.
struct Read {
    /// The register that is loaded, or compared.
    register: Register,
    compares: bool,
    length: u64,
}

impl Read {
    /// Of the instruction at `at`, if it is a load of a general register from memory, or a compare of one of 32 bits with
    /// memory. No use of the heap.
    fn at(at: usize) -> Option<Read> {
        let mut code = [0u8; 8];
        diagnostic_read(at, &mut code).then(|| Read::of(&code))?
    }

    fn of(code: &[u8]) -> Option<Read> {
        let mut read = Instruction::default();
        Decoder::new(64, code, DecoderOptions::NONE).decode_out(&mut read);
        let compares = match read.mnemonic() {
            Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx => false,
            Mnemonic::Cmp => true,
            _ => return None,
        };
        let register = read.op0_register();
        let whole = register.is_gpr64() || register.is_gpr32();
        let sound = read.op0_kind() == OpKind::Register
            && read.op1_kind() == OpKind::Memory
            && whole
            && !(compares && !register.is_gpr32())
            && read.segment_prefix() == Register::None;
        sound.then(|| Read { register, compares, length: read.len() as u64 })
    }
}

/// Where the first call of `code` ends, from its beginning: a direct one or one through a pointer.
fn first_call(code: &[u8]) -> Option<usize> {
    let mut behind = 0;
    for i in Decoder::new(64, code, DecoderOptions::NONE).iter() {
        if i.is_invalid() {
            return None;
        }
        behind += i.len();
        match i.mnemonic() {
            Mnemonic::Call => return Some(behind),
            Mnemonic::Ret | Mnemonic::Jmp => return None,
            _ => {}
        }
    }
    None
}

/// The most a script's instruction copies: its count has 16 bits.
const MOST_COPIED: u64 = 0xffff;

/// A copy from nothing onto the script's stack, in the C library's `memcpy` before it has read or changed anything.
struct Copy {
    /// Behind the interpreter's call, from the image's beginning.
    place: usize,
    to: u64,
    count: u64,
    /// Where it returns to.
    back: u64,
}

impl Copy {
    /// Of the fault of a read of `address`. The library's copy keeps nothing on the stack and has its arguments where they
    /// came until its first read; where one is not so, this is none.
    fn at(base: usize, address: usize, ctx: &CONTEXT) -> Option<Copy> {
        let mut back = [0u8; 8];
        if !diagnostic_read(ctx.Rsp as usize, &mut back) {
            return None;
        }
        let back = u64::from_le_bytes(back);
        let place = (back as usize).checked_sub(base)?;
        let (to, from, count) = (ctx.Rax, ctx.Rdx, ctx.R8);
        let sound = place != 0
            && BEHIND.iter().any(|b| b.load(Relaxed) == place)
            && (1..=MOST_COPIED).contains(&count)
            && (from..from.checked_add(count)?).contains(&(address as u64))
            && from < NOTHING_BELOW as u64
            && to >= NOTHING_BELOW as u64;
        sound.then_some(Copy { place, to, count, back })
    }

    /// Leaves zeros where the bytes were to go. No use of the heap; the system checks where it writes.
    fn empty(&self) -> bool {
        const ZEROS: [u8; 256] = [0; 256];
        let mut done = 0;
        while done < self.count {
            let (some, mut written) = ((self.count - done).min(ZEROS.len() as u64) as usize, 0);
            // SAFETY: `ZEROS` has that many, and the system refuses an address that is none.
            let ok = unsafe {
                WriteProcessMemory(GetCurrentProcess(), (self.to + done) as *const _, ZEROS.as_ptr().cast(), some, &mut written)
            };
            if ok == 0 || written != some {
                return false;
            }
            done += some as u64;
        }
        true
    }

    /// As the library's copy returns: its first argument, behind the call.
    fn done(&self, ctx: &mut CONTEXT) {
        (ctx.Rax, ctx.Rip) = (self.to, self.back);
        ctx.Rsp += 8;
    }
}

fn general(ctx: &mut CONTEXT, register: Register) -> Option<&mut u64> {
    Some(match register.full_register() {
        Register::RAX => &mut ctx.Rax,
        Register::RCX => &mut ctx.Rcx,
        Register::RDX => &mut ctx.Rdx,
        _ => return None,
    })
}

/// The flags a compare sets.
const COMPARED: u32 = 0x8d5;

/// Those of a compare of `number` with 0: nothing is borrowed and nothing overflows; zero, sign and the parity of the low
/// byte are the number's own.
fn compared_with_zero(number: u32) -> u32 {
    u32::from((number as u8).count_ones().is_multiple_of(2)) << 2 | u32::from(number == 0) << 6 | (number >> 31) << 7
}

/// Turns the answers on for the image at `base` whose BLAKE3 is `hash`, if it is the one known and each place holds a read.
/// Before the title runs.
pub fn enable_script_reads(hash: &str, base: usize) -> bool {
    let on = hash.starts_with(crate::hooks::BUILD_1_0_2_1)
        && base != 0
        && PLACES.iter().all(|place| Read::at(base + place).is_some());
    for ((from, until), behind) in COPIES.iter().zip(&BEHIND) {
        let mut code = [0u8; 32];
        let code = &mut code[..until - from];
        let call = if on && diagnostic_read(base + from, code) { first_call(code) } else { None };
        behind.store(call.map_or(0, |call| from + call), Relaxed);
    }
    BASE.store(if on { base } else { 0 }, Relaxed);
    on
}

/// For the exception handler: whether `ctx` now goes on past the read. If not, nothing was changed.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return false;
    }
    if through_nothing(fault, ctx)
        && let Some(copy) = Copy::at(base, fault.ExceptionInformation[1], ctx)
    {
        if !crate::title_faults::gets_on(copy.place, Instant::now()) || !copy.empty() {
            GIVEN_UP.fetch_add(1, Relaxed);
            return false;
        }
        copy.done(ctx);
        LAST.store(copy.place, Relaxed);
        ANSWERED.fetch_add(1, Relaxed);
        return true;
    }
    let before = *ctx;
    let Some(place) = answer(base, fault, ctx) else { return false };
    // (A number no place of `title_faults` has.)
    if !crate::title_faults::gets_on(place, Instant::now()) {
        GIVEN_UP.fetch_add(1, Relaxed);
        *ctx = before;
        return false;
    }
    LAST.store(place, Relaxed);
    ANSWERED.fetch_add(1, Relaxed);
    true
}

/// Whether `fault` is a read, by the instruction at hand, where Windows maps nothing.
fn through_nothing(fault: &EXCEPTION_RECORD, ctx: &CONTEXT) -> bool {
    fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && fault.ExceptionFlags == 0
        && fault.NumberParameters == 2
        && fault.ExceptionInformation[0] == 0
        && fault.ExceptionInformation[1] < NOTHING_BELOW
        && fault.ExceptionAddress as usize == ctx.Rip as usize
}

/// The place of the read that `fault` is, with `ctx` behind it; `None`, and nothing changed, for any other fault.
fn answer(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> Option<usize> {
    if !through_nothing(fault, ctx) {
        return None;
    }
    let place = (ctx.Rip as usize).checked_sub(base)?;
    PLACES.binary_search(&place).ok()?;
    let read = Read::at(base + place)?;
    let register = general(ctx, read.register)?;
    if read.compares {
        let flags = compared_with_zero(*register as u32);
        ctx.EFlags = ctx.EFlags & !COMPARED | flags;
    } else {
        *register = 0;
    }
    ctx.Rip += read.length;
    Some(place)
}

fn counts() -> Option<String> {
    let (answered, given_up) = (ANSWERED.load(Relaxed), GIVEN_UP.load(Relaxed));
    (answered | given_up != 0).then(|| {
        format!(
            "script reads: a script read through nothing and went on with 0, {answered} times, gave up {given_up} times; last at \
             title+{:#x}. If something in the mission does not go on, load the last save",
            LAST.load(Relaxed)
        )
    })
}

/// What the crash report says of them: what ends the run may come from there.
pub(crate) fn for_the_report() -> Option<String> {
    counts().map(|text| format!("  {text}"))
}

/// What there is to say since the last time: the first eight, then each doubling. For the one thread that asks now and
/// then.
pub fn script_reads_notice() -> Option<String> {
    static SAID: AtomicU64 = AtomicU64::new(0);
    let (said, now) = (SAID.load(Relaxed), ANSWERED.load(Relaxed));
    if now <= said || (said >= 8 && now < 2 * said) {
        return None;
    }
    SAID.store(now, Relaxed);
    let text = counts()?;
    crate::last_steps::said(format_args!("{text}"));
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_core::title_code::{in_file, player_copy};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, VirtualAlloc, VirtualFree,
    };

    /// Room for an image, of which the interpreter's pages alone are there.
    struct Image(usize);

    const FROM: usize = 0x3de_2000;
    const TO: usize = 0x3de_a000;

    impl Image {
        fn new() -> Image {
            // SAFETY: address space of ours, given back at the drop; the pages are ours to write and run.
            unsafe {
                let base = VirtualAlloc(std::ptr::null(), TO, MEM_RESERVE, PAGE_NOACCESS) as usize;
                assert_ne!(base, 0);
                let pages = VirtualAlloc((base + FROM) as *const _, TO - FROM, MEM_COMMIT, PAGE_EXECUTE_READWRITE);
                assert!(!pages.is_null());
                Image(base)
            }
        }

        fn place(&self, at: usize, code: &[u8]) {
            assert!((FROM..TO).contains(&at) && at + code.len() <= TO);
            // SAFETY: inside the pages made above.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), (self.0 + at) as *mut u8, code.len()) };
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            // SAFETY: made in `new`; nothing of it runs any more.
            unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
        }
    }

    fn reading(base: usize, at: usize, address: usize) -> (EXCEPTION_RECORD, CONTEXT) {
        // SAFETY: numbers, pointers and arrays of bytes.
        let (mut fault, mut ctx): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
        (ctx.Rax, ctx.Rcx, ctx.Rdx, ctx.Rbx) = (!0, !0, !0, !0);
        ctx.Rip = (base + at) as u64;
        fault.ExceptionAddress = ctx.Rip as *mut _;
        (fault.ExceptionCode, fault.NumberParameters) = (EXCEPTION_ACCESS_VIOLATION, 2);
        fault.ExceptionInformation[1] = address;
        (fault, ctx)
    }

    /// `mov edx, [rdx]`, `movzx ecx, byte [rcx+rdx+8]`, `mov rcx, [rcx+rdx]` and `cmp edx, [rax+8]`: ours, of the kinds the
    /// interpreter has.
    const LOAD: &[u8] = &[0x8b, 0x12];
    const LOAD_BYTE: &[u8] = &[0x0f, 0xb6, 0x4c, 0x11, 0x08];
    const LOAD_WHOLE: &[u8] = &[0x48, 0x8b, 0x0c, 0x11];
    const COMPARE: &[u8] = &[0x3b, 0x50, 0x08];

    #[test]
    fn a_read_through_nothing_gives_zero_in_its_register_alone() {
        let image = Image::new();
        let at = PLACES[3];
        for (code, registers) in [(LOAD, (!0, !0, 0)), (LOAD_BYTE, (!0, 0, !0)), (LOAD_WHOLE, (!0, 0, !0))] {
            image.place(at, code);
            let (fault, mut ctx) = reading(image.0, at, 0x2c);
            assert_eq!(answer(image.0, &fault, &mut ctx), Some(at));
            assert_eq!((ctx.Rax, ctx.Rcx, ctx.Rdx), registers, "{code:x?}");
            assert_eq!((ctx.Rip, ctx.Rbx), ((image.0 + at + code.len()) as u64, !0));
        }
    }

    #[test]
    fn a_list_that_is_not_there_has_the_length_0() {
        const CARRY: u32 = 1;
        const ZERO: u32 = 1 << 6;
        let image = Image::new();
        let at = PLACES[0];
        image.place(at, COMPARE);
        for (number, zero) in [(0u64, ZERO), (3, 0), (0xffff_ffff, 0)] {
            let (fault, mut ctx) = reading(image.0, at, 8);
            (ctx.Rdx, ctx.EFlags) = (number, COMPARED | 0x200);
            assert!(answer(image.0, &fault, &mut ctx).is_some());
            // Not below the length: the interpreter's "no such entry". The other flags stay.
            assert_eq!(ctx.EFlags & (CARRY | ZERO | 0x200), zero | 0x200, "{number:#x}");
            assert_eq!(ctx.Rdx, number);
        }
    }

    #[test]
    fn any_other_fault_stays_a_crash() {
        let image = Image::new();
        let at = PLACES[3];
        image.place(at, LOAD);
        type Change = fn(&mut EXCEPTION_RECORD, &mut CONTEXT);
        let changes: [Change; 6] = [
            |fault, _| fault.ExceptionInformation[1] = NOTHING_BELOW, // an address that was one
            |fault, _| fault.ExceptionInformation[0] = 1,            // a write
            |fault, _| fault.ExceptionCode += 1,
            |fault, _| fault.ExceptionFlags = 1,
            |_, ctx| ctx.Rip += 1,
            |fault, ctx| {
                // No place of the table.
                ctx.Rip += 0x10;
                fault.ExceptionAddress = ctx.Rip as *mut _;
            },
        ];
        for (i, change) in changes.iter().enumerate() {
            let (mut fault, mut ctx) = reading(image.0, at, 0);
            change(&mut fault, &mut ctx);
            let before = (ctx.Rip, ctx.Rax, ctx.Rcx, ctx.Rdx);
            assert_eq!(answer(image.0, &fault, &mut ctx), None, "{i}");
            assert_eq!(before, (ctx.Rip, ctx.Rax, ctx.Rcx, ctx.Rdx), "{i}");
        }
        // Another instruction there: a store, a call, a load of a byte's register.
        for code in [&[0x89, 0x12][..], &[0xff, 0x12], &[0x8a, 0x12]] {
            image.place(at, code);
            let (fault, mut ctx) = reading(image.0, at, 0);
            assert_eq!(answer(image.0, &fault, &mut ctx), None, "{code:x?}");
        }
    }

    #[test]
    fn the_places_are_in_order() {
        assert!(PLACES.is_sorted_by(|a, b| a < b));
    }

    /// The title's own code, in the player's copy (`LEONIDA_GAME_DIR`): each place is a read into a register known here, and
    /// behind a compare there is a branch.
    #[test]
    fn the_places_are_the_titles() {
        let Some(file) = player_copy() else { return };
        for at in PLACES {
            let code = in_file(&file, at, 24).unwrap();
            let read = Read::of(code).unwrap_or_else(|| panic!("no read at {at:#x}"));
            assert!(general(&mut reading(0, 0, 0).1, read.register).is_some(), "{at:#x}");
            let mut behind = Decoder::new(64, &code[read.length as usize..], DecoderOptions::NONE);
            assert!(!read.compares || behind.iter().take(4).any(|i| i.is_jcc_short_or_near()), "{at:#x}");
        }
    }

    #[test]
    fn a_call_is_found_where_it_ends() {
        // `mov r8d, ecx`, then `call rel32` or `call [rip+4]`; a jump or a return before it: none.
        assert_eq!(first_call(&[0x44, 0x8b, 0xc1, 0xe8, 1, 0, 0, 0]), Some(8));
        assert_eq!(first_call(&[0x44, 0x8b, 0xc1, 0xff, 0x15, 4, 0, 0, 0]), Some(9));
        for code in [&[0xeb, 0, 0xe8, 1, 0, 0, 0][..], &[0xc3, 0xe8, 1, 0, 0, 0], &[0x90, 0xe8, 1, 0], &[]] {
            assert_eq!(first_call(code), None, "{code:x?}");
        }
    }

    /// In the player's copy the call is where the report has it, and the other one is found.
    #[test]
    fn the_copies_are_the_titles() {
        let Some(file) = player_copy() else { return };
        let behind = COPIES.map(|(from, until)| first_call(in_file(&file, from, until - from).unwrap()).map(|call| from + call));
        assert_eq!(behind[0], Some(0x3de_6491));
        assert!(behind[1].is_some(), "{behind:x?}");
    }

    /// The C library's own copy, called from the interpreter's place with nothing to copy from: zeros come of it, just as many
    /// as asked for, and all else is as after a copy. In a process of its own, as the handler stays.
    #[test]
    fn a_copy_of_nothing_is_a_copy_of_zeros() {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        const CHILD: &str = "LEONIDA_TEST_SCRIPT_COPIES";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&child.stdout).into_owned();
            assert!(child.status.success() && said.contains("went on"), "{said}{}", String::from_utf8_lossy(&child.stderr));
            return;
        }
        // `sub rsp, 0x28`, five bytes of nothing, `call r9`; behind it `add rsp, 0x28`, `ret`.
        const CALL: &[u8] = &[0x48, 0x83, 0xec, 0x28, 0x0f, 0x1f, 0x44, 0, 0, 0x41, 0xff, 0xd1, 0x48, 0x83, 0xc4, 0x28, 0xc3];
        let image = Image::new();
        let (from, behind) = COPIES[0];
        image.place(from - 4, CALL);
        assert_eq!(first_call(&CALL[4..12]).map(|call| from + call), Some(behind));
        BEHIND[0].store(behind, Relaxed);
        BASE.store(image.0, Relaxed);
        crate::crash::report_crashes();
        // SAFETY: the C library's functions of these names, and the code placed above, which calls one of them.
        let copies = unsafe {
            let library = LoadLibraryA(c"vcruntime140.dll".as_ptr().cast());
            assert!(!library.is_null());
            [c"memcpy", c"memmove"].map(|name| GetProcAddress(library, name.as_ptr().cast()).unwrap() as usize)
        };
        // SAFETY: as above.
        let call: extern "system" fn(*mut u8, usize, usize, usize) -> *mut u8 = unsafe { std::mem::transmute(image.0 + from - 4) };
        let mut times = 0;
        for copy in copies {
            for count in 1..=255usize {
                for (address, at) in [(0, 0), (0x18, 8), (0x1ff, 5)] {
                    let mut stack = [0xa5u8; 320];
                    let to = &raw mut stack[at + 16];
                    assert_eq!(call(to, address, count, copy), to);
                    times += 1;
                    assert_eq!(ANSWERED.load(Relaxed), times, "{count} bytes from {address:#x}");
                    let zeros = at + 16..at + 16 + count;
                    assert!(stack.iter().enumerate().all(|(i, &b)| b == if zeros.contains(&i) { 0 } else { 0xa5 }), "{count}");
                }
            }
            // From memory that is there it copies, and nothing is counted.
            let (there, mut stack) = ([7u8; 64], [0u8; 64]);
            call(stack.as_mut_ptr(), there.as_ptr() as usize, 64, copy);
            assert_eq!((stack, ANSWERED.load(Relaxed)), (there, times));
        }
        println!("went on");
    }

    /// Every read of the title's, from the player's copy, run by the processor in its place: over memory that is there and
    /// empty, and through nothing with the handler the game runs with. Both leave the same behind, but for the address. In a
    /// process of its own, as the handler stays.
    #[test]
    fn a_read_of_nothing_is_a_read_of_zeros() {
        const CHILD: &str = "LEONIDA_TEST_SCRIPT_READS";
        let Some(file) = player_copy() else { return };
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&child.stdout).into_owned();
            assert!(child.status.success() && said.contains("went on: 49"), "{said}{}", String::from_utf8_lossy(&child.stderr));
            return;
        }
        // Saves rbx, sets every flag of a compare, takes rax, rcx and rdx from the three words at the argument; and puts
        // them back there with the flags behind them.
        const BEFORE: &[u8] = &[
            0x53, 0x48, 0x89, 0xcb, 0x68, 0xd7, 0x0a, 0, 0, 0x9d, 0x48, 0x8b, 0x03, 0x48, 0x8b, 0x4b, 0x08, 0x48, 0x8b, 0x53, 0x10,
        ];
        const AFTER: &[u8] =
            &[0x48, 0x89, 0x03, 0x48, 0x89, 0x4b, 0x08, 0x48, 0x89, 0x53, 0x10, 0x9c, 0x58, 0x48, 0x89, 0x43, 0x18, 0x5b, 0xc3];
        let image = Image::new();
        for at in PLACES {
            image.place(at, in_file(&file, at, 8).unwrap());
        }
        crate::crash::report_crashes();
        assert!(enable_script_reads(crate::hooks::BUILD_1_0_2_1, image.0));
        let empty = [0u64; 8];
        for (i, at) in PLACES.into_iter().enumerate() {
            let code = in_file(&file, at, 8).unwrap();
            let length = Read::of(code).unwrap().length as usize;
            let decoded = Decoder::new(64, code, DecoderOptions::NONE).decode();
            let run = |address: u64| {
                let whole = [BEFORE, &code[..length], AFTER].concat();
                image.place(at - BEFORE.len(), &whole);
                // The base register has the address, the index register (or a compare's number) 0.
                let mut words = [0u64; 4];
                let word = |r: Register| match r {
                    Register::RAX => 0,
                    Register::RCX => 1,
                    _ => 2,
                };
                words[word(decoded.memory_base())] = address;
                // SAFETY: the code placed: a function of one pointer to four words, which keeps what it must.
                let placed: extern "system" fn(*mut [u64; 4]) = unsafe { std::mem::transmute(image.0 + at - BEFORE.len()) };
                placed(&mut words);
                words.map(|w| if w == address { 0 } else { w })
            };
            let there = run(empty.as_ptr() as u64);
            assert_eq!(ANSWERED.load(Relaxed), i as u64, "{at:#x}: there was something");
            assert_eq!(run(0), there, "{at:#x}");
            assert_eq!(ANSWERED.load(Relaxed), i as u64 + 1, "{at:#x}");
        }
        assert!(script_reads_notice().is_some_and(|said| said.contains("49 times")) && script_reads_notice().is_none());
        println!("went on: {}", ANSWERED.load(Relaxed));
    }
}
